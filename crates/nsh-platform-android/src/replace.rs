//! The app of a packaged app, from its host's side: what runs instead of
//! the code in the APK ([`set_launch`]), and replacing it while it runs
//! ([`replace_app`]). The engine is replaced as `NshView.runPackage` does
//! it, with a picture of the old app over the view until the next one's
//! first frame (`NshView.replaceApp`).

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use jni::{
    JNIEnv,
    objects::{JClass, JValue},
    sys::jlong,
};
use nsh_engine::Bundle;

use crate::{
    host::{Host, host},
    java::{jni_error_kind, try_with_env},
};

type Launch =
    dyn Fn(&Bundle, &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(Bundle, PathBuf)> + Send + Sync;

static LAUNCH: Mutex<Option<Arc<Launch>>> = Mutex::new(None);
/// The view that runs the APK's own app (`NshView.loadAssetBundle`).
static APP: Mutex<Weak<Host>> = Mutex::new(Weak::new());

/// Sets what `NshView.loadAssetBundle` runs instead of the code in the APK,
/// for a host that keeps verified packages of its own: `launch` gets the
/// APK's bundle and a reader of its assets (`nsh-updater.json`), and gives
/// the bundle to run and the directory of its assets, or `None` for the
/// APK's. It runs on the UI thread, before the app starts.
pub fn set_launch(
    launch: impl Fn(&Bundle, &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(Bundle, PathBuf)>
    + Send
    + Sync
    + 'static,
) {
    *LAUNCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(launch));
}

/// Replaces the app the view of the APK's own app runs
/// (`NshView.loadAssetBundle`) with `bundle`, its assets in `asset_dir`
/// (`None`: the APK's), while the process, the activity and the view stay:
/// the running engine stops (its state is lost, its storage is flushed),
/// and `bundle` starts as at launch. The view shows a picture of the old
/// content until the next app's first frame.
///
/// `on_start` runs on the UI thread between the two: the old app's code no
/// longer runs, the new one's has not begun.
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
    let app = APP.lock().unwrap_or_else(PoisonError::into_inner).upgrade();
    let Some(app) = app else {
        return log::warn!("no view runs the app: nothing to replace");
    };
    let replacement = Box::into_raw(Box::new(Replacement {
        bundle,
        asset_dir,
        on_start: Box::new(on_start),
    })) as jlong;
    let asked = try_with_env(|env| {
        env.call_method(
            app.view.as_obj(),
            "replaceApp",
            "(J)V",
            &[JValue::Long(replacement)],
        )
        .map(|_| ())
    });
    if let Err(err) = asked {
        log::error!("cannot replace the app: {}", jni_error_kind(&err));
        // SAFETY: Java did not get the replacement.
        drop(unsafe { Box::from_raw(replacement as *mut Replacement) });
    }
}

/// What [`replace_app`] was asked, while Java holds it.
struct Replacement {
    bundle: Bundle,
    asset_dir: Option<PathBuf>,
    on_start: Box<dyn FnOnce() + Send>,
}

/// `app`, whose assets the view now reads, is about to run `shipped`, the
/// APK's own code: what runs instead, if a host said so.
pub(crate) fn launch(env: &mut JNIEnv<'_>, app: &Arc<Host>, shipped: &Bundle) -> Option<Bundle> {
    *APP.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(app);
    let launch = LAUNCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let (bundle, assets) = launch(shipped, &|path| app.read_asset(&format!("asset:/{path}")))?;
    match use_assets(env, app, Some(&assets)) {
        Ok(()) => Some(bundle),
        Err(err) => {
            log::error!(
                "cannot set the package's assets, running the app's own: {}",
                jni_error_kind(&err)
            );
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

/// The picture is up: `replacement` runs under it (taking it).
#[unsafe(no_mangle)]
extern "system" fn Java_com_longbridge_nsh_Native_replaceNow(
    mut env: JNIEnv<'_>,
    _: JClass<'_>,
    handle: jlong,
    replacement: jlong,
) {
    // SAFETY: Java passes its live handle and a replacement it never uses
    // again.
    let (app, replacement) =
        unsafe { (host(handle), Box::from_raw(replacement as *mut Replacement)) };
    let Replacement {
        bundle,
        asset_dir,
        on_start,
    } = *replacement;
    app.stop_app();
    if let Err(err) = use_assets(&mut env, app, asset_dir.as_ref()) {
        log::error!("cannot set the app's assets: {}", jni_error_kind(&err));
    }
    on_start();
    app.load(bundle);
}

/// Frees a replacement whose view is gone.
#[unsafe(no_mangle)]
extern "system" fn Java_com_longbridge_nsh_Native_replaceDrop(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    replacement: jlong,
) {
    // SAFETY: Java passes a replacement it never uses again.
    drop(unsafe { Box::from_raw(replacement as *mut Replacement) });
}
