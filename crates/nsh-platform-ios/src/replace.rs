//! Replacing the standalone app's code while it runs ([`replace_app`]):
//! the engine is replaced as [`crate::AppView::load`] does it (a development
//! reload), with a picture of the old app over the window until the next
//! one's first frame.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use dispatch2::{DispatchQueue, DispatchTime};
use nsh_engine::Bundle;
use objc2::{MainThreadMarker, msg_send, rc::Retained, runtime::AnyObject, sel};
use objc2_ui_kit::{UIGestureRecognizerState, UIView, UIWindow};

use crate::image::AssetBase;

/// How long a composition or a gesture of the user's may hold a
/// replacement back.
const SETTLE_MS: u64 = 3_000;
/// How often [`busy`] is asked meanwhile.
const SETTLE_POLL_MS: u64 = 100;
/// The picture goes this long after an app that shows nothing started.
const ABANDONED_MS: u64 = 15_000;

thread_local! {
    /// The picture of the replaced app, over the standalone window.
    static COVER: RefCell<Option<Retained<UIView>>> = const { RefCell::new(None) };
    static SERIAL: Cell<u64> = const { Cell::new(0) };
}

/// Replaces the app [`crate::run_app`] runs with `bundle`, its assets in
/// `asset_base`, while the process and its window stay: the running engine
/// stops (its state is lost, its storage is flushed), and `bundle` starts
/// as at launch. The window shows a picture of the old content until the
/// next app's first frame.
///
/// `on_start` runs on the main thread between the two: the old app's code
/// no longer runs, the new one's has not begun.
///
/// May be called from any thread; it waits (a few seconds at most) for a
/// composition or a gesture under way to end. Verify a downloaded package
/// first ([`Bundle::from_package`]): nothing here can fail before the old
/// app is gone. A bundle that does not run is told to [`Bundle::trial`],
/// and replaced by calling this again. With no standalone app this has no
/// effect.
pub fn replace_app(
    bundle: Bundle,
    asset_base: Option<AssetBase>,
    on_start: impl FnOnce() + Send + 'static,
) {
    DispatchQueue::main().exec_async(move || {
        settle(Instant::now(), move || {
            crate::app::replace_running(bundle, asset_base, on_start);
        });
    });
}

/// Runs `f` once the user is in the middle of nothing, or has been for too
/// long.
fn settle(since: Instant, f: impl FnOnce() + Send + 'static) {
    let waited = since.elapsed().as_millis() as u64;
    if waited < SETTLE_MS && crate::app::window().is_some_and(|window| busy(&window)) {
        after(SETTLE_POLL_MS, move || settle(since, f));
    } else {
        f();
    }
}

pub(crate) fn after(ms: u64, f: impl FnOnce() + Send + 'static) {
    let when = DispatchTime::NOW.time((ms * 1_000_000) as i64);
    if let Err(err) = DispatchQueue::main().after(when, f) {
        let reason = match err {
            dispatch2::QueueAfterError::TimeOverflow => "time overflow",
            _ => "scheduling error",
        };
        log::error!("cannot wait to replace the app: {reason}");
    }
}

/// Whether the user composes text with an input method, or a gesture (a
/// scroll, a drag) is under way in `view`.
fn busy(view: &UIView) -> bool {
    let gesture = view.gestureRecognizers().is_some_and(|gestures| {
        gestures.iter().any(|g| {
            matches!(
                g.state(),
                UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
            )
        })
    });
    gesture || composes(view) || view.subviews().iter().any(|child| busy(&child))
}

fn composes(view: &UIView) -> bool {
    if !view.isFirstResponder() {
        return false;
    }
    // SAFETY: NSObject's method; `markedTextRange` is `UITextInput`'s, an
    // object or nil.
    unsafe {
        let takes_text: bool = msg_send![view, respondsToSelector: sel!(markedTextRange)];
        if !takes_text {
            return false;
        }
        let range: Option<Retained<AnyObject>> = msg_send![view, markedTextRange];
        range.is_some()
    }
}

/// Puts a picture of `window` over it, unless one is there: the app under
/// it has shown nothing yet.
pub(crate) fn cover(window: &UIWindow) {
    COVER.with_borrow_mut(|cover| {
        if cover.is_none()
            && let Some(picture) = window.snapshotViewAfterScreenUpdates(false)
        {
            picture.setFrame(window.bounds());
            window.addSubview(&picture);
            *cover = Some(picture);
        }
    });
    let serial = SERIAL.get() + 1;
    SERIAL.set(serial);
    after(ABANDONED_MS, move || {
        if SERIAL.get() == serial {
            uncover();
        }
    });
}

/// The app's first frame is mounted: in the same transaction, the picture
/// goes.
pub(crate) fn uncover() {
    if let Some(cover) = COVER.with_borrow_mut(Option::take) {
        debug_assert!(MainThreadMarker::new().is_some());
        cover.removeFromSuperview();
    }
}
