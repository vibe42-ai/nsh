//! The app of a packaged app, from its host's side: what runs instead of
//! the code in the APK ([`set_launch`]), and replacing it while it runs
//! ([`replace_app`]). The engine is replaced as `NshView.runPackage` does
//! it, with a picture of the old app over the view until the next one's
//! first frame (`NshView.replaceApps`).

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

use jni::{
    JNIEnv,
    objects::{JClass, JObject, JValue},
    sys::{jlong, jsize},
};
use nsh_engine::Bundle;

use crate::{
    host::{Host, host},
    java::try_with_env,
};

type Launch =
    dyn Fn(&Bundle, &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(Bundle, PathBuf)> + Send + Sync;

static LAUNCH: Mutex<Option<Arc<Launch>>> = Mutex::new(None);
/// The views that run the APK's own app (`NshView.loadAssetBundle`), one per
/// window of it.
static APPS: Mutex<Vec<Weak<Host>>> = Mutex::new(Vec::new());

fn apps() -> MutexGuard<'static, Vec<Weak<Host>>> {
    APPS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many views run the APK's own app (`NshView.loadAssetBundle`): one per
/// window of it. While [`set_launch`]'s closure chooses what a view runs,
/// that view does not count, so 0 there is the app's launch.
pub fn running_apps() -> usize {
    apps().iter().filter_map(Weak::upgrade).count()
}

/// Sets what `NshView.loadAssetBundle` runs instead of the code in the APK,
/// for a host that keeps verified packages of its own: `launch` gets the
/// APK's bundle and a reader of its assets (`nsh-updater.json`), and gives
/// the bundle to run and the directory of its assets, or `None` for the
/// APK's. It runs on the UI thread, before the app starts, once for each view
/// ([`running_apps`] tells the first).
pub fn set_launch(
    launch: impl Fn(&Bundle, &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(Bundle, PathBuf)>
    + Send
    + Sync
    + 'static,
) {
    *LAUNCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(launch));
}

/// Replaces the app the views of the APK's own app run
/// (`NshView.loadAssetBundle`) with `bundle`, its assets in `asset_dir`
/// (`None`: the APK's), while the process, the activities and the views stay:
/// the running engines stop (their state is lost, their storage is flushed),
/// and `bundle` starts in each view as at launch. A view shows a picture of
/// the old content until its next app's first frame.
///
/// `on_start` runs on the UI thread, once, between the two: the old app's
/// code no longer runs in any view, the new one's has not begun. A view
/// destroyed meanwhile is not waited for.
///
/// May be called from any thread; it waits (a few seconds at most) for a
/// composition or a touch under way to end. Verify a downloaded package
/// first ([`Bundle::from_package`]): nothing here can fail before the old
/// app is gone. A bundle that does not run is told to [`Bundle::trial`],
/// and replaced by calling this again. With no such view this has no
/// effect.
pub fn replace_app(
    bundle: Bundle,
    asset_dir: Option<PathBuf>,
    on_start: impl FnOnce() + Send + 'static,
) {
    let views: Vec<Arc<Host>> = apps().iter().filter_map(Weak::upgrade).collect();
    if views.is_empty() {
        return log::warn!("no view runs the app: nothing to replace");
    }
    let replacement = Arc::new(Replacement {
        bundle,
        asset_dir,
        progress: Mutex::new(Progress {
            running: views.len(),
            stopped: Vec::new(),
            on_start: Some(Box::new(on_start)),
        }),
    });
    let parts: Vec<jlong> = views
        .iter()
        .map(|_| Box::into_raw(Box::new(replacement.clone())) as jlong)
        .collect();
    // One call for all the views, so that Java has every part or none.
    let asked = try_with_env(|env| ask(env, &views, &parts));
    if let Err(err) = asked {
        log::error!("cannot replace the app: {err}");
        for part in parts {
            // SAFETY: Java did not get it.
            drop(unsafe { Box::from_raw(part as *mut Arc<Replacement>) });
        }
    }
}

/// Hands each of `views` its part of a replacement (`NshView.replaceApps`).
fn ask(env: &mut JNIEnv<'_>, views: &[Arc<Host>], parts: &[jlong]) -> jni::errors::Result<()> {
    let Some(first) = views.first() else {
        return Ok(());
    };
    // From a view, as a native thread finds no class of the app by its name.
    let class = env.get_object_class(first.view.as_obj())?;
    let count = jsize::try_from(views.len()).unwrap_or(jsize::MAX);
    let array = env.new_object_array(count, "java/lang/Object", JObject::null())?;
    for (i, view) in (0..count).zip(views) {
        env.set_object_array_element(&array, i, view.view.as_obj())?;
    }
    let handles = env.new_long_array(count)?;
    env.set_long_array_region(&handles, 0, parts)?;
    env.call_static_method(
        class,
        "replaceApps",
        "([Ljava/lang/Object;[J)V",
        &[JValue::Object(&array), JValue::Object(&handles)],
    )
    .map(|_| ())
}

/// What [`replace_app`] was asked. Java holds a handle of it for each view.
struct Replacement {
    bundle: Bundle,
    asset_dir: Option<PathBuf>,
    progress: Mutex<Progress>,
}

struct Progress {
    /// The views whose app runs still: the next ones start once it is 0.
    running: usize,
    /// Those whose app stopped, under their pictures.
    stopped: Vec<Weak<Host>>,
    on_start: Option<Box<dyn FnOnce() + Send>>,
}

impl Replacement {
    /// The app of a view stopped, or (`None`) the view is gone: the last one
    /// starts the next app in all of them. On the UI thread.
    fn ended(&self, env: &mut JNIEnv<'_>, view: Option<Weak<Host>>) {
        let (stopped, on_start) = {
            let mut progress = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
            progress.stopped.extend(view);
            progress.running = progress.running.saturating_sub(1);
            if progress.running > 0 {
                return;
            }
            (
                std::mem::take(&mut progress.stopped),
                progress.on_start.take(),
            )
        };
        // One destroyed since it stopped ([`forget`]) starts nothing.
        let views: Vec<Arc<Host>> = apps()
            .iter()
            .filter(|app| stopped.iter().any(|view| view.ptr_eq(app)))
            .filter_map(Weak::upgrade)
            .collect();
        for view in &views {
            if let Err(err) = use_assets(env, view, self.asset_dir.as_ref()) {
                log::error!("cannot set the app's assets: {err}");
            }
        }
        if let Some(on_start) = on_start {
            on_start();
        }
        for view in &views {
            view.load(self.bundle.clone());
        }
    }
}

/// `app`, whose assets the view now reads, is about to run `shipped`, the
/// APK's own code: what runs instead, if a host said so.
pub(crate) fn launch(env: &mut JNIEnv<'_>, app: &Arc<Host>, shipped: &Bundle) -> Option<Bundle> {
    // The view counts as running the app once what it runs is chosen.
    forget(app);
    let chosen = choose(env, app, shipped);
    apps().push(Arc::downgrade(app));
    chosen
}

/// `app`'s view runs the APK's own app no more: it was destroyed.
pub(crate) fn forget(app: &Arc<Host>) {
    let app = Arc::downgrade(app);
    apps().retain(|other| !other.ptr_eq(&app));
}

fn choose(env: &mut JNIEnv<'_>, app: &Arc<Host>, shipped: &Bundle) -> Option<Bundle> {
    let launch = LAUNCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let (bundle, assets) = launch(shipped, &|path| app.read_asset(&format!("asset:/{path}")))?;
    match use_assets(env, app, Some(&assets)) {
        Ok(()) => Some(bundle),
        Err(err) => {
            log::error!("cannot set the package's assets, running the app's own: {err}");
            None
        }
    }
}

/// The app reads its assets from `dir`, or (`None`) from the APK. Before
/// its engine starts: it may read some (fonts) at once.
fn use_assets(env: &mut JNIEnv<'_>, app: &Host, dir: Option<&PathBuf>) -> jni::errors::Result<()> {
    let view = app.view.as_obj();
    match dir {
        Some(dir) => {
            let dir = env.new_string(dir.to_string_lossy())?;
            env.call_method(
                view,
                "usePackageAssets",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&dir)],
            )?
        }
        None => env.call_method(view, "useAppAssets", "()V", &[])?,
    };
    Ok(())
}

/// The picture is up: the view's app stops under it, and the next one starts
/// there once every view's has (taking `replacement`).
#[unsafe(no_mangle)]
extern "system" fn Java_com_longbridge_nsh_Native_replaceNow(
    mut env: JNIEnv<'_>,
    _: JClass<'_>,
    handle: jlong,
    replacement: jlong,
) {
    // SAFETY: Java passes its live handle and a replacement it never uses
    // again.
    let (app, replacement) = unsafe {
        (
            host(handle),
            Box::from_raw(replacement as *mut Arc<Replacement>),
        )
    };
    app.stop_app();
    replacement.ended(&mut env, Some(Arc::downgrade(app)));
}

/// Gives up `replacement` for a view that is gone.
#[unsafe(no_mangle)]
extern "system" fn Java_com_longbridge_nsh_Native_replaceDrop(
    mut env: JNIEnv<'_>,
    _: JClass<'_>,
    replacement: jlong,
) {
    // SAFETY: Java passes a replacement it never uses again.
    let replacement = unsafe { Box::from_raw(replacement as *mut Arc<Replacement>) };
    replacement.ended(&mut env, None);
}
