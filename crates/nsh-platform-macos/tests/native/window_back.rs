//! The back keys in a window of the app's own reach the app's back
//! listeners (`on_back_press`, TS `BackHandler`) added in it: Escape,
//! Option+Left and Command+[ go to them when no dialog is open in the
//! window, and a dialog open there takes Escape first. A listener added in
//! another window does not hear them; when none takes a back key, it goes
//! back in the window it was pressed in (`Command::Back` on that window's
//! root), where a window with `closeOnEscape` closes, once however many
//! such keys came. Read from real AppKit key events.

use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use nsh_core::{
    ModalAnimation,
    desktop::{WindowAttributes, WindowKind},
    element::{desktop, modal},
    prelude::*,
};
use nsh_platform_macos::{
    self as platform,
    objc2::{MainThreadMarker, MainThreadOnly},
    objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent,
        NSEventModifierFlags, NSEventType, NSWindow, NSWindowStyleMask,
    },
    objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize, NSString},
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Case {
    /// The three back keys reach the window's listener.
    Keys = 0,
    /// A dialog open in the window takes Escape; the listener hears none.
    Dialog = 1,
    /// A listener of another window hears nothing; the window closes on
    /// Escape.
    OtherWindow = 2,
    /// The window's listener leaves Option+Left: the window, with
    /// nothing to go back to, closes on it.
    Leaves = 3,
    /// The listener leaves two Option+Left pressed before the first
    /// `Command::Back` came: the window closes once.
    Twice = 4,
}

impl Case {
    const ALL: [(Self, &'static str); 5] = [
        (
            Self::Keys,
            "Escape, Option+Left and Command+[ reach the window's listener",
        ),
        (Self::Dialog, "a dialog in the window takes Escape first"),
        (
            Self::OtherWindow,
            "another window's listener does not hear it",
        ),
        (
            Self::Leaves,
            "a back key the listener leaves closes the window",
        ),
        (
            Self::Twice,
            "two back keys the listener leaves close the window once",
        ),
    ];

    fn current() -> Self {
        Self::ALL[CASE.load(Ordering::SeqCst)].0
    }
}

static CASE: AtomicUsize = AtomicUsize::new(0);
/// Back presses the listener heard.
static PRESSES: AtomicUsize = AtomicUsize::new(0);
/// Close requests the dialog heard.
static DIALOG_CANCELS: AtomicUsize = AtomicUsize::new(0);
/// The dialog is open.
static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
/// The probe window's closes the app heard.
static CLOSES: AtomicUsize = AtomicUsize::new(0);

const PROBE: &str = "NSH Back probe";
const OTHER: &str = "NSH Back other";

fn listen() {
    on_back_press(|| {
        PRESSES.fetch_add(1, Ordering::SeqCst);
        !matches!(Case::current(), Case::Leaves | Case::Twice)
    });
}

fn probe() -> impl IntoElement {
    let window = desktop::current_window();
    set_timeout(Duration::ZERO, move || window.focus());
    let case = Case::current();
    if case != Case::OtherWindow {
        listen();
    }
    let open = signal(case == Case::Dialog);
    view().flex_1().child(when(
        move || open.get(),
        move || {
            DIALOG_OPEN.store(true, Ordering::SeqCst);
            cleanup(|| DIALOG_OPEN.store(false, Ordering::SeqCst));
            modal()
                .animation(ModalAnimation::None)
                .on_cancel(move || {
                    DIALOG_CANCELS.fetch_add(1, Ordering::SeqCst);
                    open.set(false);
                })
                .child(view().w(px(80.0)).h(px(40.0)))
        },
    ))
}

fn other() -> impl IntoElement {
    listen();
    view().flex_1()
}

#[component]
#[allow(clippy::field_reassign_with_default)]
fn Opener() -> impl IntoElement {
    let case = Case::current();
    let mut attributes = WindowAttributes::default();
    attributes.activate = Some(false);
    attributes.close_on_escape = Some(matches!(
        case,
        Case::OtherWindow | Case::Leaves | Case::Twice
    ));
    let mut quiet = WindowAttributes::default();
    quiet.activate = Some(false);
    view()
        .flex_1()
        .child(
            desktop::window()
                .id("back-probe")
                .title(PROBE)
                .kind(WindowKind::Normal)
                .attributes(attributes)
                .open(true)
                .on_open_change(|change| {
                    if !change.open {
                        CLOSES.fetch_add(1, Ordering::SeqCst);
                    }
                })
                .content(probe),
        )
        .child(when(
            move || case == Case::OtherWindow,
            move || {
                desktop::window()
                    .id("back-other")
                    .title(OTHER)
                    .kind(WindowKind::Normal)
                    .attributes(quiet.clone())
                    .open(true)
                    .content(other)
            },
        ))
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.005));
    }
}

fn settle() {
    NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.2));
}

fn send_key(
    app: &NSApplication,
    window: &NSWindow,
    chars: &str,
    mods: NSEventModifierFlags,
    code: u16,
) {
    let characters = NSString::from_str(chars);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, mods,
        0.0, window.windowNumber(), None, &characters, &characters, false, code,
    ).unwrap();
    app.sendEvent(&event);
}

fn escape(app: &NSApplication, window: &NSWindow) {
    send_key(app, window, "\u{1b}", NSEventModifierFlags::empty(), 53);
}

fn shown(app: &NSApplication, title: &str) -> Option<objc2::rc::Retained<NSWindow>> {
    app.windows()
        .iter()
        .find(|w| w.title().to_string() == title && w.isVisible())
}

pub(super) fn run() {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    for (case, name) in Case::ALL {
        CASE.store(case as usize, Ordering::SeqCst);
        PRESSES.store(0, Ordering::SeqCst);
        DIALOG_CANCELS.store(0, Ordering::SeqCst);
        DIALOG_OPEN.store(false, Ordering::SeqCst);
        CLOSES.store(0, Ordering::SeqCst);
        // SAFETY: created on the main thread and retained until after close.
        let main = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(320.0, 240.0)),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        let surface = platform::AppView::new(mtm, platform::AppOptions::default());
        main.setContentView(Some(&surface.view()));
        surface.load(platform::App::Rust(platform::Root::of::<Opener>()));
        main.orderFrontRegardless();
        let mut probe = None;
        until("the probe window shows", || {
            probe = shown(&app, PROBE);
            probe.is_some()
                && (case != Case::OtherWindow || shown(&app, OTHER).is_some())
                && (case != Case::Dialog || DIALOG_OPEN.load(Ordering::SeqCst))
        });
        let probe = probe.unwrap();
        settle();
        match case {
            Case::Keys => {
                escape(&app, &probe);
                until("Escape reaches the listener", || {
                    PRESSES.load(Ordering::SeqCst) == 1
                });
                send_key(&app, &probe, "\u{f702}", NSEventModifierFlags::Option, 123);
                until("Option+Left reaches the listener", || {
                    PRESSES.load(Ordering::SeqCst) == 2
                });
                send_key(&app, &probe, "[", NSEventModifierFlags::Command, 33);
                until("Command+[ reaches the listener", || {
                    PRESSES.load(Ordering::SeqCst) == 3
                });
                assert!(probe.isVisible(), "the listener took the keys");
            }
            Case::Dialog => {
                escape(&app, &probe);
                until("the dialog hears Escape and closes", || {
                    DIALOG_CANCELS.load(Ordering::SeqCst) == 1
                        && !DIALOG_OPEN.load(Ordering::SeqCst)
                });
                assert_eq!(
                    PRESSES.load(Ordering::SeqCst),
                    0,
                    "the dialog takes Escape before the listener"
                );
                escape(&app, &probe);
                until("the next Escape reaches the listener", || {
                    PRESSES.load(Ordering::SeqCst) == 1
                });
            }
            Case::OtherWindow => {
                escape(&app, &probe);
                until("Escape nothing took closes the window", || {
                    !probe.isVisible()
                });
                assert_eq!(
                    PRESSES.load(Ordering::SeqCst),
                    0,
                    "another window's listener must not hear it"
                );
            }
            Case::Leaves => {
                send_key(&app, &probe, "\u{f702}", NSEventModifierFlags::Option, 123);
                until(
                    "the listener leaves Option+Left and the window closes",
                    || PRESSES.load(Ordering::SeqCst) == 1 && !probe.isVisible(),
                );
            }
            Case::Twice => {
                send_key(&app, &probe, "\u{f702}", NSEventModifierFlags::Option, 123);
                send_key(&app, &probe, "\u{f702}", NSEventModifierFlags::Option, 123);
                until("the listener leaves both and the window closes", || {
                    PRESSES.load(Ordering::SeqCst) == 2 && CLOSES.load(Ordering::SeqCst) >= 1
                });
                settle();
                assert_eq!(CLOSES.load(Ordering::SeqCst), 1, "the window closes once");
            }
        }
        surface.stop();
        main.close();
        settle();
        println!("window back: {name} passed");
    }
}
