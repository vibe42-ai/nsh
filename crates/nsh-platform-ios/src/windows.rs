//! The windows of a standalone app that may have several
//! ([`crate::run_app`]): on an iPad, where its Info.plist sets
//! `UIApplicationSupportsMultipleScenes`, the user or the app opens more of
//! them, and each runs an engine of its own, with what
//! [`AppOptions::next_window`] gives it.
//!
//! A window is named by its key: a string the app gives it ([`open`]), or one
//! made for it when the user opens it. Its app reads it as the launch
//! parameter `window` (`host.params.window` of `nsh/host`). The key belongs to
//! the window's scene session, so it is the same when the system takes the
//! window out of memory and brings it back, and after the app is launched
//! again. [`AppOptions::window_closed`] tells of one that is gone for good.
//!
//! A window is asked for with a user activity of type [`ACTIVITY`], which the
//! app's Info.plist lists in `NSUserActivityTypes`.
//!
//! Every function is called on the main thread; elsewhere it does nothing.
//!
//! [`AppOptions::next_window`]: crate::AppOptions::next_window
//! [`AppOptions::window_closed`]: crate::AppOptions::window_closed

use std::ptr::NonNull;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{AnyThread, MainThreadMarker, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{
    NSDictionary, NSError, NSMutableDictionary, NSString, NSUserActivity, ns_string,
};
use objc2_ui_kit::{
    UIApplication, UISceneConnectionOptions, UISceneSession, UIWindowSceneSessionRoleApplication,
};

/// The type of the user activity a window is asked for with.
pub const ACTIVITY: &str = "nsh.window";

/// The entry of a session's and an activity's `userInfo` that holds the key.
const KEY: &str = "nsh.window";

/// Opens a window of `key`, or brings the one that has it to the front.
/// Whether the system was asked: false where the app has one window only.
/// One it then does not open is told to
/// [`AppOptions::window_closed`](crate::AppOptions::window_closed).
pub fn open(key: &str) -> bool {
    let Some(app) = application() else {
        return false;
    };
    if let Some(session) = session(&app, key) {
        activate(&app, Some(&session), None, key);
        return true;
    }
    let activity = NSUserActivity::initWithActivityType(
        NSUserActivity::alloc(),
        &NSString::from_str(ACTIVITY),
    );
    let value = NSString::from_str(key);
    let info = NSDictionary::<NSString, AnyObject>::from_slices(
        &[ns_string!(KEY)],
        &[value.as_ref() as &AnyObject],
    );
    // SAFETY: a dictionary of strings, which a user activity takes.
    unsafe { activity.setUserInfo(Some(info.cast_unchecked())) };
    activate(&app, None, Some(&activity), key);
    true
}

/// Brings the window of `key` to the front. Whether there is one.
pub fn focus(key: &str) -> bool {
    let Some(app) = application() else {
        return false;
    };
    let Some(session) = session(&app, key) else {
        return false;
    };
    activate(&app, Some(&session), None, key);
    true
}

/// Closes the window of `key` for good. Whether there is one.
pub fn close(key: &str) -> bool {
    let Some(app) = application() else {
        return false;
    };
    let Some(session) = session(&app, key) else {
        return false;
    };
    let failed = RcBlock::new(|error: NonNull<NSError>| {
        // SAFETY: UIKit passes a valid NSError for the call.
        let error = unsafe { error.as_ref() };
        log::warn!("a window did not close: {}", error.localizedDescription());
    });
    app.requestSceneSessionDestruction_options_errorHandler(&session, None, Some(&failed));
    true
}

/// The keys of the app's windows, those the system took out of memory
/// included.
pub fn keys() -> Vec<String> {
    let Some(app) = application() else {
        return Vec::new();
    };
    app.openSessions()
        .iter()
        .filter(|session| is_window(session))
        .filter_map(|session| key_of(&session))
        .collect()
}

/// The application, on the main thread, where it may have several windows.
fn application() -> Option<Retained<UIApplication>> {
    let app = UIApplication::sharedApplication(MainThreadMarker::new()?);
    app.supportsMultipleScenes().then_some(app)
}

/// Whether `session` is a window's, not an external display's.
fn is_window(session: &UISceneSession) -> bool {
    // SAFETY: reading an immutable UIKit constant.
    *session.role() == *unsafe { UIWindowSceneSessionRoleApplication }
}

fn session(app: &UIApplication, key: &str) -> Option<Retained<UISceneSession>> {
    app.openSessions()
        .iter()
        .find(|session| is_window(session) && key_of(session).as_deref() == Some(key))
}

/// Shows `session`, or a new window of `key` with `activity`.
#[allow(
    deprecated,
    reason = "its replacement (`activateSceneSessionForRequest:`) is iOS 17's"
)]
fn activate(
    app: &UIApplication,
    session: Option<&UISceneSession>,
    activity: Option<&NSUserActivity>,
    key: &str,
) {
    let key = key.to_owned();
    let failed = RcBlock::new(move |error: NonNull<NSError>| {
        // SAFETY: UIKit passes a valid NSError for the call.
        let error = unsafe { error.as_ref() };
        log::warn!(
            "a window did not come to the front: {}",
            error.localizedDescription()
        );
        let key = key.clone();
        DispatchQueue::main().exec_async(move || {
            if !keys().contains(&key) && !crate::app::has_window(&key) {
                crate::app::closed(key);
            }
        });
    });
    app.requestSceneSessionActivation_userActivity_options_errorHandler(
        session,
        activity,
        None,
        Some(&failed),
    );
}

/// The key of `session`'s window: the running window's, or the one it was
/// given ([`name`]).
pub(crate) fn key_of(session: &UISceneSession) -> Option<String> {
    crate::app::window_key(session).or_else(|| {
        let info = session.userInfo()?;
        // SAFETY: a dictionary of any keys and values is an `NSDictionary`.
        text(unsafe { info.cast_unchecked() })
    })
}

/// The key of a window that `session` connects with `options`: its own, the
/// one it was opened with ([`open`]), or a new one.
pub(crate) fn key_for(session: &UISceneSession, options: &UISceneConnectionOptions) -> String {
    key_of(session)
        .or_else(|| {
            options
                .userActivities()
                .iter()
                .find_map(|activity| text(&*activity.userInfo()?))
        })
        .unwrap_or_else(new_key)
}

/// Gives `session` the key of its window, which the system keeps with it.
pub(crate) fn name(session: &UISceneSession, key: &str) {
    let info = match session.userInfo() {
        Some(info) => NSMutableDictionary::dictionaryWithDictionary(&info),
        None => NSMutableDictionary::new(),
    };
    let value = NSString::from_str(key);
    info.insert(ns_string!(KEY), value.as_ref() as &AnyObject);
    // SAFETY: the entry added is a string, which a session keeps.
    unsafe { session.setUserInfo(Some(&info)) };
}

/// The key `info` holds.
fn text(info: &NSDictionary) -> Option<String> {
    let value = info.objectForKey(ns_string!(KEY))?;
    Some(value.downcast_ref::<NSString>()?.to_string())
}

fn new_key() -> String {
    // SAFETY: NSUUID's documented constructor and `UUIDString`.
    unsafe {
        let id: Retained<AnyObject> = msg_send![objc2::class!(NSUUID), UUID];
        let text: Retained<NSString> = msg_send![&*id, UUIDString];
        text.to_string()
    }
}
