//! `replace_app`: a running standalone app gets other code, and its native
//! windows stay where the user has them, also when the code that came does
//! not run and the one before returns. In a process of its own with a real
//! `NSApplication`, off the screen (`AppOptions::headless`).

use std::{
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

use nsh_engine::{AppError, Trial};
use nsh_platform_macos::{
    self as platform, Bundle,
    objc2::{MainThreadMarker, rc::Retained},
    objc2_app_kit::{NSApplication, NSWindow},
    objc2_foundation::{NSPoint, NSRect, NSSize},
};

const FRAME: NSRect = NSRect::new(NSPoint::new(140.0, 160.0), NSSize::new(420.0, 340.0));

/// An app with the windows `ids`, each titled `<name> <id>`; `hidden` of
/// them the app hides.
fn app(name: &str, ids: &[&str], hidden: &str) -> Bundle {
    let windows: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"Window({{ id: "{id}", title: "{name} {id}",
                    get children() {{ return element("view"); }} }})"#
            )
        })
        .collect();
    Bundle::source(format!(
        r#"
        import {{ mount }} from "nsh";
        import {{ Application, Window }} from "nsh/desktop";
        import {{ element }} from "nsh:rt";
        mount(() => {{
            Application.setQuitMode("explicit");
            setTimeout(() => Window.get("{hidden}")?.hide(), 300);
            return [{}];
        }});
        "#,
        windows.join(",")
    ))
}

fn windows() -> Vec<Retained<NSWindow>> {
    let mtm = MainThreadMarker::new().unwrap();
    NSApplication::sharedApplication(mtm).windows().to_vec()
}

fn titled(title: &str) -> Option<Retained<NSWindow>> {
    windows()
        .into_iter()
        .find(|w| w.title().to_string() == title)
}

fn after(ms: u64, f: impl FnOnce() + Send + 'static) {
    let when = dispatch2::DispatchTime::NOW.time((ms * 1_000_000) as i64);
    dispatch2::DispatchQueue::main().after(when, f).unwrap();
}

/// Runs `then` once `ready`.
fn wait(what: &'static str, ready: fn() -> bool, then: impl FnOnce() + Send + 'static) {
    fn again(
        attempt: usize,
        what: &'static str,
        ready: fn() -> bool,
        then: impl FnOnce() + Send + 'static,
    ) {
        if ready() {
            return then();
        }
        let seen = || -> Vec<(String, bool)> {
            let all = windows();
            all.iter()
                .map(|w| (w.title().to_string(), w.isVisible()))
                .collect()
        };
        assert!(attempt < 100, "never: {what}: {:?}", seen());
        after(100, move || again(attempt + 1, what, ready, then));
    }
    again(0, what, ready, then);
}

fn number(title: &str) -> isize {
    titled(title).expect(title).windowNumber()
}

/// The numbers of the windows `main` and `tucked` as the first app opened
/// them.
static NUMBERS: Mutex<(isize, isize)> = Mutex::new((0, 0));
static STARTS: AtomicUsize = AtomicUsize::new(0);
static FAILED: AtomicBool = AtomicBool::new(false);

#[derive(Debug)]
struct Watched;

impl Trial for Watched {
    fn healthy(&self) {}
    fn failed(&self, _error: &AppError) {
        FAILED.store(true, SeqCst);
    }
}

/// The app `name` has the windows of the first one, as the user had them.
fn check(name: &str) {
    let main = titled(&format!("{name} main")).unwrap();
    let (number, tucked) = *NUMBERS.lock().unwrap();
    assert_eq!(main.windowNumber(), number, "{name}: another window");
    assert!(main.isVisible());
    assert_eq!(main.frame(), FRAME, "{name}: it moved");
    let hidden = titled(&format!("{name} tucked")).unwrap();
    assert_eq!(hidden.windowNumber(), tucked, "{name}: another window");
    assert!(!hidden.isVisible(), "{name}: a hidden window showed");
    let covers = main
        .contentView()
        .unwrap()
        .subviews()
        .iter()
        .filter(|v| v.class().name().to_bytes() == b"NshReplaceCover")
        .count();
    assert_eq!(covers, 0, "{name}: the picture stayed");
}

fn started() {
    STARTS.fetch_add(1, SeqCst);
}

fn first() {
    let main = titled("one main").unwrap();
    main.setFrame_display(FRAME, true);
    *NUMBERS.lock().unwrap() = (number("one main"), number("one tucked"));
    // From another thread, as a host does it.
    std::thread::spawn(|| {
        platform::replace_app(app("two", &["main", "tucked"], ""), None, started);
    });
    wait(
        "the second app's windows",
        || titled("two main").is_some() && titled("two tucked").is_some(),
        || after(500, second),
    );
}

fn second() {
    check("two");
    assert!(
        titled("one other").is_some(),
        "closed before the app could open it"
    );
    wait(
        "the window left over closes",
        || titled("one other").is_none_or(|w| !w.isVisible()),
        broken,
    );
}

fn broken() {
    let mut bundle = Bundle::source("throw new Error(\"broken\");".into());
    bundle.trial = Some(Arc::new(Watched));
    platform::replace_app(bundle, None, started);
    wait(
        "the broken app fails",
        || FAILED.load(SeqCst),
        || {
            let main = titled("two main").expect("the window stays");
            assert!(main.isVisible());
            platform::replace_app(app("three", &["main", "tucked"], ""), None, started);
            wait(
                "the third app's windows",
                || titled("three main").is_some() && titled("three tucked").is_some(),
                || {
                    after(500, || {
                        check("three");
                        assert_eq!(STARTS.load(SeqCst), 3);
                        platform::quit_app();
                    })
                },
            );
        },
    );
}

pub(super) fn run_case() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(40));
        eprintln!("replace_app timed out");
        std::process::exit(2);
    });
    after(100, || {
        wait(
            "the first app's windows",
            || {
                titled("one main").is_some_and(|w| w.isVisible())
                    && titled("one other").is_some_and(|w| w.isVisible())
                    && titled("one tucked").is_some()
            },
            // The app hides `tucked` meanwhile.
            || after(600, first),
        )
    });
    let options = platform::AppOptions {
        title: "host".into(),
        headless: true,
        ..platform::AppOptions::default()
    };
    let source = platform::AppSource::Bundle(app("one", &["main", "other", "tucked"], "tucked"));
    assert_eq!(
        platform::run_app(source, options),
        std::process::ExitCode::SUCCESS
    );
    println!("replaced {} times", STARTS.load(SeqCst));
}

pub(super) fn run() {
    let output = Command::new(std::env::current_exe().unwrap())
        .arg("--ignored")
        .env("NSH_REPLACE_APP_CASE", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("replaced 3 times"), "{stdout}\n{stderr}");
    println!("replace_app: ok");
}
