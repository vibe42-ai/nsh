//! Replacing the standalone app's code while it runs ([`replace_app`]).
//!
//! The engine is replaced the way a development reload does it
//! ([`crate::AppView::load`]): the running one stops, a new one starts on
//! the same surface. A reload also closes the app's windows and opens new
//! ones; here the GTK windows stay. Before the engine stops, each normal
//! window leaves the surface showing a picture of its content ([`keep`]);
//! when the next app opens a window with the same id, it gets that GTK
//! window ([`adopt`]), and the picture goes with its first frame
//! ([`crate::window`]). Windows the next app does not open again close
//! shortly after its first one shows.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk4::{self as gtk, glib, prelude::*};
use nsh_core::desktop::WindowKind;
use nsh_engine::{Bundle, EngineConfig, HotUpdate};

use crate::{image::AssetBase, surface::Surface, window::Kept};

/// How long a composition or a press of the user's may hold a replacement
/// back.
const SETTLE: Duration = Duration::from_secs(3);
/// How often it is asked meanwhile.
const SETTLE_POLL: Duration = Duration::from_millis(100);
/// The windows the next app has not opened by then close: this long after
/// one of its windows first shows, for those it opens once it has data...
const UNCLAIMED: Duration = Duration::from_secs(3);
/// ... or after it started, when it opens none.
const ABANDONED: Duration = Duration::from_secs(15);

/// The windows waiting for the next app, and which replacement they wait
/// for.
#[derive(Default)]
pub(crate) struct Replacing {
    kept: RefCell<Vec<Kept>>,
    serial: Cell<u64>,
    /// The engine is being replaced: [`Surface::stop`] leaves the windows.
    under_way: Cell<bool>,
}

/// Replaces the app [`crate::run_app`] runs with `bundle`, its assets in
/// `asset_base`, while the process and its windows stay: the running engine
/// stops (its state is lost, its storage is flushed), and `bundle` starts
/// as at launch. Each normal window of the app keeps its GTK window, its
/// place, mode and focus, showing a picture of the old content until the
/// next app's first frame, when `bundle` opens a window with the same id;
/// the others close. A window that is hidden stays hidden.
///
/// `on_start` runs on the main thread between the two: the old app's code
/// no longer runs, the new one's has not begun.
///
/// May be called from any thread; it waits (a few seconds at most) for a
/// composition or a press under way to end. Verify a downloaded package
/// first ([`Bundle::from_package`]): nothing here can fail before the old
/// app is gone. A bundle that does not run is told to [`Bundle::trial`],
/// and replaced by calling this again. With no standalone runner this has
/// no effect.
pub fn replace_app(
    bundle: Bundle,
    asset_base: Option<AssetBase>,
    on_start: impl FnOnce() + Send + 'static,
) {
    // Not while a surface applies its batch: the engine stops.
    glib::idle_add_once(move || {
        settle(Instant::now(), move || {
            crate::app::replace_running(bundle, asset_base, on_start);
        });
    });
}

/// Applies a development update to the app [`crate::run_app`] runs, in place:
/// the changed modules run again, everything else keeps its state. For a host
/// that takes its bundles from a dev server itself (`nsh_dev::DevClient`),
/// without this crate's `dev` feature. The running bundle must be one the dev
/// server sent (the hot format, [`nsh_engine::Policy::development`]).
///
/// `on_failed` runs on the main thread when the update cannot be applied in
/// place: load its whole bundle with [`replace_app`]. An update whose code
/// throws is logged instead, as the next one can fix it. May be called from
/// any thread. A [`replace_app`] before it may still wait for the user to
/// finish: send updates only once its `on_start` ran.
pub fn patch_app(update: HotUpdate, on_failed: impl Fn() + Send + 'static) {
    glib::idle_add_once(move || {
        crate::app::patch_running(update, on_failed);
    });
}

/// Runs `f` once the user is in the middle of nothing, or has been for too
/// long.
fn settle(since: Instant, f: impl FnOnce() + 'static) {
    let busy = crate::app::standalone_surface()
        .is_some_and(|surface| crate::input::pressed(&surface) || crate::text_input::composing());
    if busy && since.elapsed() < SETTLE {
        glib::timeout_add_local_once(SETTLE_POLL, move || settle(since, f));
    } else {
        f();
    }
}

/// Replaces what `surface` runs with `config`'s app, keeping its windows.
pub(crate) fn start(surface: &Rc<Surface>, config: EngineConfig, on_start: impl FnOnce()) {
    let replacing = &surface.replacing;
    // Those a replacement before this one kept, and its app did not open
    // yet, wait on.
    let kept = crate::window::keep(surface);
    replacing.kept.borrow_mut().extend(kept);
    replacing.serial.set(replacing.serial.get() + 1);
    replacing.under_way.set(true);
    surface.stop();
    on_start();
    surface.start(config);
    replacing.under_way.set(false);
    close_later(surface, ABANDONED);
}

/// The kept window with the app's id `name`, for a window of `kind` the
/// next app opens.
pub(crate) fn adopt(surface: &Surface, name: &str, kind: WindowKind) -> Option<Kept> {
    if kind != WindowKind::Normal {
        return None;
    }
    let mut kept = surface.replacing.kept.borrow_mut();
    let at = kept.iter().position(|k| k.name == name)?;
    Some(kept.swap_remove(at))
}

/// A window of the next app has its first frame: those it did not open
/// again close soon.
pub(crate) fn first_frame(surface: &Rc<Surface>) {
    close_later(surface, UNCLAIMED);
}

fn close_later(surface: &Rc<Surface>, wait: Duration) {
    if surface.replacing.kept.borrow().is_empty() {
        return;
    }
    let serial = surface.replacing.serial.get();
    let weak = Rc::downgrade(surface);
    glib::timeout_add_local_once(wait, move || {
        if let Some(surface) = weak.upgrade()
            && surface.replacing.serial.get() == serial
        {
            close_kept(&surface);
        }
    });
}

/// The surface stops: the windows still waiting for an app close, unless
/// it stops to start the next one.
pub(crate) fn stopped(surface: &Surface) {
    if !surface.replacing.under_way.get() {
        close_kept(surface);
    }
}

fn close_kept(surface: &Surface) {
    let kept = surface.replacing.kept.take();
    for k in kept {
        k.window.destroy();
    }
}

/// A picture of what `widget` shows now, stretched over what it is put on;
/// `None` when it shows nothing.
pub(crate) fn picture(widget: &gtk::Widget) -> Option<gtk::Picture> {
    if !widget.is_mapped() || widget.width() <= 0 || widget.height() <= 0 {
        return None;
    }
    let now = gtk::WidgetPaintable::new(Some(widget)).current_image();
    let picture = gtk::Picture::for_paintable(&now);
    picture.set_can_shrink(true);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    Some(picture)
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use super::*;

    #[test]
    fn patch_running_reports_failure_without_standalone_app() {
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        crate::app::patch_running(
            HotUpdate {
                name: "hot-1.js".to_owned(),
                code: String::new(),
                source_map: None,
            },
            move || flag.store(true, Ordering::SeqCst),
        );
        assert!(failed.load(Ordering::SeqCst));
    }
}
