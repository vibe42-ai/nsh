use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};

use nsh_core::Color;
use nsh_engine::{Bundle, Root};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::AnyObject,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{
    NSBundle, NSDictionary, NSObject, NSObjectProtocol, NSSet, NSString, NSURL, NSUserActivity,
    ns_string,
};
use objc2_ui_kit::{
    UIApplication, UIApplicationDelegate, UIColor, UIInterfaceOrientationMask, UIResponder,
    UIScene, UISceneConfiguration, UISceneConnectionOptions, UISceneDelegate, UISceneSession,
    UIUserInterfaceStyle, UIView, UIViewController, UIWindow, UIWindowScene, UIWindowSceneDelegate,
    UIWindowSceneSessionRoleApplication,
};

use crate::{image::AssetBase, surface::SurfaceOptions, system::ScreenState, view::AppView};

/// Size of the Mac Catalyst window: an iPhone-sized simulator.
const CATALYST_WINDOW: CGSize = CGSize {
    width: 390.0,
    height: 844.0,
};

/// What a standalone app runs.
#[derive(Debug, Clone)]
#[allow(
    clippy::large_enum_variant,
    reason = "one source per app; keep the public constructor API without allocation"
)]
pub enum AppSource {
    /// A Rust app: its root component.
    Rust(Root),
    /// A JS bundle shipped with (or passed to) the app.
    Bundle(Bundle),
    /// A dev server (`ws://host:port/ws`); bundles are pushed on every
    /// rebuild.
    #[cfg(feature = "dev")]
    DevServer(String),
}

/// What a window opened after the first one runs, and where its assets are
/// ([`AppOptions::next_window`]).
type NextWindow = Arc<dyn Fn() -> Option<(Bundle, Option<AssetBase>)> + Send + Sync>;
/// Told the key of a window that is gone ([`AppOptions::window_closed`]).
type WindowClosed = Arc<dyn Fn(String) + Send + Sync>;

/// Options for [`run_app`].
#[derive(Clone, Default)]
pub struct AppOptions {
    /// Log per-commit timings.
    pub trace: bool,
    /// Where bundled image assets are (for [`AppSource::Bundle`]); dev
    /// servers serve them themselves.
    pub asset_base: Option<AssetBase>,
    /// Where the apps keep their data, each in `<support_dir>/<app id>`:
    /// `None` uses the app's own data directory
    /// ([`SurfaceOptions::support_dir`]'s default).
    pub support_dir: Option<std::path::PathBuf>,
    /// Where the apps keep their caches (the images they downloaded) and
    /// how much each keeps ([`SurfaceOptions::cache`]).
    pub cache: nsh_engine::CacheOptions,
    /// Logs the performance monitor's readings once a second
    /// ([`SurfaceOptions::fps`]).
    pub fps: bool,
    /// The app's channel with the apps it runs (`nsh/host`): their launch
    /// parameters, events to them and handlers of their calls and posts
    /// ([`SurfaceOptions::host`]). A new one by default. It is the first
    /// window's; each further one starts with its parameters and handlers
    /// ([`nsh_engine::HostChannel::for_another_view`]). The parameter
    /// `window` is each window's key ([`crate::windows`]).
    pub host: nsh_engine::HostChannel,
    /// What each window opened after the first one runs, where the app has
    /// several ([`crate::windows`]); called on the main thread. Without it, or
    /// when it gives `None`, a window runs what the first one was started
    /// with, or was replaced with since ([`crate::replace_app`]).
    pub next_window: Option<NextWindow>,
    /// Told the key ([`crate::windows`]) of each window that is gone for good:
    /// closed by the user or the app, or one asked for that the system did not
    /// open. A window the system only took out of memory is not. Called on
    /// the main thread, where the app has several windows; those closed while
    /// it did not run are told after its next launch.
    pub window_closed: Option<WindowClosed>,
}

impl std::fmt::Debug for AppOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppOptions")
            .field("trace", &self.trace)
            .field("asset_base", &self.asset_base)
            .field("support_dir", &self.support_dir)
            .field("cache", &self.cache)
            .field("fps", &self.fps)
            .field("host", &self.host)
            .field("next_window", &self.next_window.is_some())
            .field("window_closed", &self.window_closed.is_some())
            .finish()
    }
}

/// Whether `path` is inside the app's own bundle (which the system verifies
/// and keeps read-only): the only place bytecode files load from.
pub fn in_app_bundle(path: &std::path::Path) -> bool {
    let bundle = objc2_foundation::NSBundle::mainBundle()
        .bundlePath()
        .to_string();
    match (std::fs::canonicalize(path), std::fs::canonicalize(bundle)) {
        (Ok(path), Ok(bundle)) => path.starts_with(bundle),
        _ => false,
    }
}

/// Launch parameters, handed from [`run_app`] to the scene delegate that
/// UIKit instantiates by class.
static LAUNCH: Mutex<Option<(AppSource, AppOptions)>> = Mutex::new(None);

/// A window of the standalone app, with an engine of its own.
struct AppWindow {
    /// The scene session it belongs to (`persistentIdentifier`).
    session: RefCell<String>,
    /// Its key ([`crate::windows`]).
    key: String,
    window: Retained<UIWindow>,
    view: AppView,
}

thread_local! {
    /// The app's windows, oldest first, those whose scene the system took
    /// included.
    static WINDOWS: RefCell<Vec<Rc<AppWindow>>> = const { RefCell::new(Vec::new()) };
    /// What the app runs, once it launched.
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

struct Running {
    /// For its further windows; `None` where it has one only.
    source: Option<AppSource>,
    options: AppOptions,
}

/// The app's windows, out of `WINDOWS`: what runs in them may open or close
/// one.
fn app_windows() -> Vec<Rc<AppWindow>> {
    WINDOWS.with_borrow(Clone::clone)
}

define_class!(
    #[unsafe(super(UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    pub(crate) struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl UIApplicationDelegate for AppDelegate {
        // Before launching finishes, or a press that starts the app is lost.
        #[unsafe(method(application:willFinishLaunchingWithOptions:))]
        fn will_finish_launching(
            &self,
            _application: &UIApplication,
            _options: Option<&objc2::runtime::AnyObject>,
        ) -> bool {
            crate::notifications::install();
            true
        }

        #[unsafe(method_id(application:configurationForConnectingSceneSession:options:))]
        fn configuration_for_scene(
            &self,
            _application: &UIApplication,
            session: &UISceneSession,
            _options: &UISceneConnectionOptions,
        ) -> Retained<UISceneConfiguration> {
            let config = UISceneConfiguration::initWithName_sessionRole(
                UISceneConfiguration::alloc(self.mtm()),
                None,
                &session.role(),
            );
            // SAFETY: `SceneDelegate` implements `UIWindowSceneDelegate`.
            unsafe { config.setDelegateClass(Some(SceneDelegate::class())) };
            config
        }

        #[unsafe(method(application:didDiscardSceneSessions:))]
        fn did_discard_scenes(
            &self,
            application: &UIApplication,
            sessions: &NSSet<UISceneSession>,
        ) {
            // With one window, the app's goes to its next scene (`connect`).
            if application.supportsMultipleScenes() {
                for session in sessions.iter() {
                    discard(&session);
                }
            }
        }
    }
);

define_class!(
    #[unsafe(super(UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct SceneDelegate;

    unsafe impl NSObjectProtocol for SceneDelegate {}

    unsafe impl UISceneDelegate for SceneDelegate {
        #[unsafe(method(scene:willConnectToSession:options:))]
        fn will_connect(
            &self,
            scene: &UIScene,
            session: &UISceneSession,
            options: &UISceneConnectionOptions,
        ) {
            // SAFETY: reading an immutable UIKit constant.
            if *session.role() != *unsafe { UIWindowSceneSessionRoleApplication } {
                return;
            }
            let Some(scene) = scene.downcast_ref::<UIWindowScene>() else {
                return;
            };
            let Some(window) = connect(self.mtm(), scene, session, options) else {
                return;
            };
            // The link that launched the app, if one did.
            // SAFETY: a documented property, a set of `UIOpenURLContext`;
            // nil when no link launched the app (iOS 27 returns nil, not an
            // empty set).
            let contexts: Option<Retained<NSSet<AnyObject>>> =
                unsafe { msg_send![options, URLContexts] };
            if let Some(contexts) = contexts {
                window.url_schemes(&contexts);
            }
            // An address continued from another device (Handoff), or a
            // Universal Link, that launched the app.
            // SAFETY: a documented property, a set of `NSUserActivity`; read
            // as nullable, as `URLContexts` above.
            let activities: Option<Retained<NSSet<NSUserActivity>>> =
                unsafe { msg_send![options, userActivities] };
            for activity in activities.iter().flat_map(|set| set.iter()) {
                window.continue_activity(&activity);
            }
        }

        // Links of the schemes the app claims (`CFBundleURLTypes`) while it
        // runs.
        #[unsafe(method(scene:openURLContexts:))]
        fn open_url_contexts(&self, scene: &UIScene, contexts: &NSSet<AnyObject>) {
            match window_in(scene) {
                Some(window) => window.url_schemes(contexts),
                None => log::warn!("link dropped: no app runs"),
            }
        }

        // An address continued while the app runs (`SurfaceOptions::handoff`),
        // or a Universal Link.
        #[unsafe(method(scene:continueUserActivity:))]
        fn continue_user_activity(&self, scene: &UIScene, activity: &NSUserActivity) {
            match window_in(scene) {
                Some(window) => window.continue_activity(activity),
                None => log::warn!("link dropped: no app runs"),
            }
        }
    }

    unsafe impl UIWindowSceneDelegate for SceneDelegate {}
);

const WHITE_BACKDROP: Color = Color::rgba(255, 255, 255, 255);

/// A window's root controller's state.
#[derive(Default)]
pub(crate) struct RootState {
    /// The backdrop the app set last; none while the window still shows the
    /// launch screen's color, before the app's first frame.
    backdrop: Cell<Option<Color>>,
    /// The status bar and the orientations the window's app asked for.
    screen: Rc<ScreenState>,
}

define_class!(
    /// The window's root controller: shows the status bar the app sets,
    /// and takes the orientations of the page shown.
    #[unsafe(super(UIViewController, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RootState]
    pub(crate) struct RootController;

    impl RootController {
        #[unsafe(method(preferredStatusBarStyle))]
        fn preferred_status_bar_style(&self) -> objc2_ui_kit::UIStatusBarStyle {
            self.ivars().screen.status_bar_style()
        }

        #[unsafe(method(prefersStatusBarHidden))]
        fn prefers_status_bar_hidden(&self) -> bool {
            self.ivars().screen.status_bar_hidden()
        }

        #[unsafe(method(prefersHomeIndicatorAutoHidden))]
        fn prefers_home_indicator_auto_hidden(&self) -> bool {
            self.ivars().screen.full_screen()
        }

        #[unsafe(method(preferredStatusBarUpdateAnimation))]
        fn preferred_status_bar_update_animation(&self) -> objc2_ui_kit::UIStatusBarAnimation {
            self.ivars().screen.status_bar_animation()
        }

        #[unsafe(method(supportedInterfaceOrientations))]
        fn supported_interface_orientations(&self) -> UIInterfaceOrientationMask {
            if let Some(mask) = self.ivars().screen.page_orientations() {
                return mask;
            }
            // SAFETY: calling the superclass implementation.
            unsafe { msg_send![super(self), supportedInterfaceOrientations] }
        }
    }
);

impl RootController {
    fn install(window: &UIWindow) -> Retained<UIView> {
        let this = Self::alloc(window.mtm()).set_ivars(RootState::default());
        // SAFETY: the superclass's designated initializer, without a nib.
        let controller: Retained<Self> = unsafe {
            msg_send![super(this), initWithNibName: None::<&NSString>, bundle: None::<&NSBundle>]
        };
        controller.apply_appearance(window, crate::system::appearance());
        let root = controller.view().expect("view controller has a view");
        // The launch screen's color until the app's first frame sets a
        // backdrop, so launching goes from the launch screen to the app
        // without a flash (in dark mode too: the color has both variants).
        let background = launch_background().unwrap_or_else(UIColor::whiteColor);
        root.setBackgroundColor(Some(&background));
        window.setBackgroundColor(Some(&background));
        window.setRootViewController(Some(&controller));
        root
    }

    pub(crate) fn for_surface(root: &UIView) -> Option<(Retained<Self>, Retained<UIWindow>)> {
        let window = root.window()?;
        let controller = window.rootViewController()?.downcast::<Self>().ok()?;
        let view = controller.viewIfLoaded()?;
        root.isDescendantOfView(&view)
            .then_some((controller, window))
    }

    /// The status bar and the orientations the window's app asked for.
    pub(crate) fn screen(&self) -> Rc<ScreenState> {
        self.ivars().screen.clone()
    }

    pub(crate) fn set_backdrop(&self, window: &UIWindow, color: Option<Color>) {
        // A surface without a background still draws black text by default.
        let color = color.unwrap_or(WHITE_BACKDROP);
        if self.ivars().backdrop.replace(Some(color)) == Some(color) {
            return;
        }
        let background = if color == WHITE_BACKDROP {
            UIColor::whiteColor()
        } else {
            let (r, g, b, a) = color.to_f64();
            UIColor::colorWithRed_green_blue_alpha(r, g, b, a)
        };
        let root = self.view().expect("view controller has a view");
        root.setBackgroundColor(Some(&background));
        window.setBackgroundColor(Some(&background));
    }

    /// Whether the window still shows the launch screen's color: the app
    /// has set no backdrop yet.
    pub(crate) fn shows_launch_color(&self) -> bool {
        self.ivars().backdrop.get().is_none()
    }

    pub(crate) fn apply_appearance(&self, window: &UIWindow, style: UIUserInterfaceStyle) {
        window.setOverrideUserInterfaceStyle(style);
        self.setOverrideUserInterfaceStyle(style);
    }
}

/// The color of the app's launch screen: the asset its Info.plist names in
/// `UILaunchScreen` (`UIColorName`, which `nsh package` writes for `nsh.json`
/// `ios.launchScreen.background`), with its light and dark variants.
fn launch_background() -> Option<Retained<UIColor>> {
    let screen = NSBundle::mainBundle()
        .objectForInfoDictionaryKey(ns_string!("UILaunchScreen"))?
        .downcast::<NSDictionary>()
        .ok()?;
    let name = screen
        .objectForKey(ns_string!("UIColorName"))?
        .downcast::<NSString>()
        .ok()?;
    UIColor::colorNamed(&name)
}

impl AppWindow {
    /// Hands the address `activity` carries ([`nsh_platform_apple::handoff`])
    /// to the window's app as a link: one handed off from another device, or a
    /// web link (a Universal Link), which the core checks as every link.
    fn continue_activity(&self, activity: &NSUserActivity) {
        if let Some(url) = nsh_platform_apple::handoff::continued_url(activity)
            .or_else(|| nsh_platform_apple::handoff::web_link(activity))
        {
            self.view.url_scheme(url);
        }
    }

    /// Hands the URLs of `contexts` (`UIOpenURLContext`s) to the window's app.
    fn url_schemes(&self, contexts: &NSSet<AnyObject>) {
        for context in contexts.iter() {
            // SAFETY: `UIOpenURLContext`'s documented `URL` property.
            let url: Retained<NSURL> = unsafe { msg_send![&*context, URL] };
            if let Some(url) = url.absoluteString() {
                self.view.url_scheme(url.to_string());
            }
        }
    }

    /// Shows the window, as it is, with what is presented over it, in `scene`
    /// of `session`.
    fn enter(&self, scene: &UIWindowScene, session: &UISceneSession) {
        *self.session.borrow_mut() = session.persistentIdentifier().to_string();
        crate::windows::name(session, &self.key);
        hide_title(scene);
        self.window.setWindowScene(Some(scene));
        self.window.makeKeyAndVisible();
    }
}

/// The app's window of session `id` (`persistentIdentifier`).
fn window_of_session(id: &str) -> Option<Rc<AppWindow>> {
    app_windows()
        .into_iter()
        .find(|window| *window.session.borrow() == *id)
}

/// The app's window in `scene`.
fn window_in(scene: &UIScene) -> Option<Rc<AppWindow>> {
    window_of_session(&scene.session().persistentIdentifier().to_string())
}

/// The key of the app's window of `session`, if it has one.
pub(crate) fn window_key(session: &UISceneSession) -> Option<String> {
    window_of_session(&session.persistentIdentifier().to_string()).map(|window| window.key.clone())
}

fn connect(
    mtm: MainThreadMarker,
    scene: &UIWindowScene,
    session: &UISceneSession,
    connection: &UISceneConnectionOptions,
) -> Option<Rc<AppWindow>> {
    // The system takes the scene of an app in the background when it needs
    // its memory, and connects another when the user comes back, while the
    // process, the app and its window live on: the window goes to the new
    // scene. An app of one window has its own back whatever the session.
    let several = UIApplication::sharedApplication(mtm).supportsMultipleScenes();
    let known = window_of_session(&session.persistentIdentifier().to_string())
        .or_else(|| app_windows().into_iter().next().filter(|_| !several));
    if let Some(window) = known {
        window.enter(scene, session);
        return Some(window);
    }
    let launch = LAUNCH.lock().unwrap_or_else(|e| e.into_inner()).take();
    let running = match launch {
        Some((source, options)) => {
            RUNNING.set(Some(Running {
                source: several.then(|| source.clone()),
                options: options.clone(),
            }));
            Some((source, options))
        }
        None => next_window(),
    };
    let Some((source, options)) = running else {
        log::error!("no app to launch");
        return None;
    };
    let key = crate::windows::key_for(session, connection);
    let mut params = options.host.params();
    params.insert("window".into(), key.clone().into());
    options.host.set_params(params);
    if let Some(restrictions) = scene.sizeRestrictions() {
        // Only Mac Catalyst has resizable windows.
        restrictions.setMinimumSize(CATALYST_WINDOW);
        restrictions.setMaximumSize(CATALYST_WINDOW);
    }
    let window = UIWindow::initWithWindowScene(UIWindow::alloc(mtm), scene);
    let root = RootController::install(&window);
    let view = AppView::new(
        mtm,
        root.bounds(),
        SurfaceOptions {
            trace: options.trace,
            fps: options.fps,
            asset_base: options.asset_base,
            support_dir: options
                .support_dir
                .or_else(|| SurfaceOptions::default().support_dir),
            cache: options.cache,
            // An app on its own (the development host, the release runner),
            // not a module embedded in another app.
            limits: nsh_engine::Limits::standalone(),
            handoff: nsh_platform_apple::handoff::declared(),
            host: options.host,
            ..SurfaceOptions::default()
        },
    );
    root.addSubview(view.view());
    let window = Rc::new(AppWindow {
        session: RefCell::default(),
        key,
        window,
        view,
    });
    window.enter(scene, session);
    WINDOWS.with_borrow_mut(|windows| windows.push(window.clone()));
    match source {
        AppSource::Rust(root) => window.view.run(root),
        AppSource::Bundle(bundle) => window.view.load(bundle),
        #[cfg(feature = "dev")]
        AppSource::DevServer(url) => window.view.connect_dev_server(url),
    }
    Some(window)
}

/// What a window after the first one runs.
fn next_window() -> Option<(AppSource, AppOptions)> {
    let (source, mut options) = RUNNING.with_borrow(|running| {
        let running = running.as_ref()?;
        Some((running.source.clone(), running.options.clone()))
    })?;
    options.host = options.host.for_another_view();
    match options.next_window.as_ref().and_then(|next| next()) {
        Some((bundle, assets)) => {
            options.asset_base = assets;
            Some((AppSource::Bundle(bundle), options))
        }
        None => Some((source?, options)),
    }
}

/// The window of `session` is closed for good: its app stops, and the host is
/// told.
fn discard(session: &UISceneSession) {
    let id = session.persistentIdentifier().to_string();
    let window = window_of_session(&id);
    let key = window
        .as_ref()
        .map(|window| window.key.clone())
        .or_else(|| crate::windows::key_of(session));
    if let Some(window) = window {
        WINDOWS.with_borrow_mut(|windows| windows.retain(|w| !Rc::ptr_eq(w, &window)));
        crate::replace::uncover_window(&window.window);
        window.view.stop();
        crate::system::set_orientations(0, window.view.view());
        window.window.setHidden(true);
        window.window.setWindowScene(None);
    }
    if let Some(key) = key {
        closed(key);
    }
}

/// Tells the host the window of `key` is gone ([`AppOptions::window_closed`]).
pub(crate) fn closed(key: String) {
    let told = RUNNING.with_borrow(|running| running.as_ref()?.options.window_closed.clone());
    // The system may tell of one closed earlier before the first window is up.
    let told = told.or_else(|| {
        let launch = LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
        launch.as_ref()?.1.window_closed.clone()
    });
    if let Some(told) = told {
        told(key);
    }
}

/// Whether the app shows a window of `key`, or keeps it while the system took
/// its scene.
pub(crate) fn has_window(key: &str) -> bool {
    app_windows().iter().any(|window| window.key == key)
}

/// The standalone app's windows.
pub(crate) fn windows() -> Vec<Retained<UIWindow>> {
    app_windows()
        .iter()
        .map(|window| window.window.clone())
        .collect()
}

/// The standalone app's window that shows surface `view`, also while a
/// full-screen modal has taken the view out of it.
pub(crate) fn window_of(view: &UIView) -> Option<Retained<UIWindow>> {
    app_windows()
        .iter()
        .find(|window| view.isDescendantOfView(window.view.view()))
        .map(|window| window.window.clone())
}

/// [`crate::replace_app`], on the main thread, once nothing holds it back.
pub(crate) fn replace_running(
    bundle: Bundle,
    asset_base: Option<AssetBase>,
    on_start: impl FnOnce(),
) {
    let windows = app_windows();
    if windows.is_empty() {
        return log::warn!("no standalone app runs: nothing to replace");
    }
    for app in &windows {
        crate::replace::cover(&app.window);
        app.view.stop();
        // The next app locks none and shows no page yet, and says nothing of
        // it: what the old one held the screen to goes with it.
        crate::system::set_orientations(0, app.view.view());
        app.view.set_asset_base(asset_base.clone());
    }
    RUNNING.with_borrow_mut(|running| {
        if let Some(running) = running
            && let Some(source) = &mut running.source
        {
            *source = AppSource::Bundle(bundle.clone());
            running.options.asset_base = asset_base;
        }
    });
    on_start();
    if let Some((last, others)) = windows.split_last() {
        for app in others {
            app.view.load(bundle.clone());
        }
        last.view.load(bundle);
    }
}

/// Mac Catalyst: hides the window's title and toolbar, so the title bar is
/// a transparent strip over the content (like iOS's status bar) and stacks
/// show their own header (kept in the window with the iPad style,
/// `navigation::keep_in_window`), with the app's colors, below the window
/// controls. The window's title would otherwise repeat the header's.
fn hide_title(scene: &UIWindowScene) {
    // `UIWindowScene.titlebar` exists only on Mac Catalyst (objc2 does not
    // declare it).
    if !scene.respondsToSelector(objc2::sel!(titlebar)) {
        return;
    }
    // SAFETY: `titlebar` returns a `UITitlebar` (or nil).
    let titlebar: Option<Retained<AnyObject>> = unsafe { msg_send![scene, titlebar] };
    let Some(titlebar) = titlebar else { return };
    // SAFETY: `UITitlebar`'s setters: `titleVisibility` is an NSInteger
    // enum (1 is `UITitlebarTitleVisibilityHidden`), `toolbar` a nullable
    // `NSToolbar`.
    unsafe {
        let _: () = msg_send![&*titlebar, setTitleVisibility: 1isize];
        let _: () = msg_send![&*titlebar, setToolbar: Option::<&AnyObject>::None];
    }
}

/// Runs a standalone app full-window. Never returns.
///
/// On an iPad, an app whose Info.plist sets `UIApplicationSupportsMultipleScenes`
/// may have several windows, each with an engine of its own
/// ([`crate::windows`]).
///
/// Must be called on the main thread, before any other UIKit use. The
/// application delegate's callbacks reach the observers added before it
/// ([`crate::on_application_event`]).
pub fn run_app(source: AppSource, options: AppOptions) -> ! {
    let mtm = MainThreadMarker::new().expect("run_app must be called on the main thread");
    *LAUNCH.lock().expect("launch lock") = Some((source, options));
    let delegate = NSString::from_str(
        crate::application::delegate_class()
            .name()
            .to_str()
            .expect("class name is UTF-8"),
    );
    UIApplication::main(None, Some(&delegate), mtm)
}

#[cfg(test)]
mod tests {
    use nsh_core::{Color, platform::Appearance};
    use objc2::MainThreadMarker;
    use objc2_core_foundation::CGRect;
    use objc2_ui_kit::{
        UIColor, UIUserInterfaceStyle as Style, UIView, UIViewController, UIWindow,
    };

    use super::{AppView, RootController};
    use crate::system::set_appearance;

    #[test]
    #[ignore = "requires a UIKit main-thread harness"]
    fn standalone_backdrops_keep_unstyled_text_readable_and_follow_app_colors() {
        let mtm = MainThreadMarker::new().expect("UIKit needs the main thread");
        let surface = UIView::new(mtm);
        set_appearance(Appearance::Dark, &surface);

        let window = UIWindow::new(mtm);
        let root = RootController::install(&window);
        let controller = window.rootViewController().unwrap();
        let assert_backdrop = |expected: &UIColor| {
            assert_eq!(root.backgroundColor().as_deref(), Some(expected));
            assert_eq!(window.backgroundColor().as_deref(), Some(expected));
        };
        assert_backdrop(&UIColor::whiteColor());
        assert_eq!(window.overrideUserInterfaceStyle(), Style::Dark);
        assert_eq!(controller.overrideUserInterfaceStyle(), Style::Dark);

        window.addSubview(&root);
        root.addSubview(&surface);
        for (appearance, style) in [
            (Appearance::Light, Style::Light),
            (Appearance::Dark, Style::Dark),
            (Appearance::System, Style::Unspecified),
        ] {
            set_appearance(appearance, &surface);
            assert_eq!(window.overrideUserInterfaceStyle(), style);
            assert_eq!(controller.overrideUserInterfaceStyle(), style);
            assert_eq!(surface.overrideUserInterfaceStyle(), style);
            assert_backdrop(&UIColor::whiteColor());
        }

        let controller = controller.downcast::<RootController>().unwrap();
        // The first frame without a background of the app's own leaves the
        // launch screen's color for white.
        assert!(controller.shows_launch_color());
        controller.set_backdrop(&window, None);
        assert!(!controller.shows_launch_color());
        assert_backdrop(&UIColor::whiteColor());
        for color in [Color::BLACK, Color::rgba(242, 242, 247, 255)] {
            controller.set_backdrop(&window, Some(color));
            let (r, g, b, a) = color.to_f64();
            assert_backdrop(&UIColor::colorWithRed_green_blue_alpha(r, g, b, a));
        }
        controller.set_backdrop(&window, None);
        assert_backdrop(&UIColor::whiteColor());
    }

    #[cfg(feature = "js")]
    #[test]
    #[ignore = "requires a UIKit main-thread harness"]
    fn animated_backdrop_follows_color_only_while_the_view_covers_the_surface() {
        use std::{cell::RefCell, sync::Arc};

        use dispatch2::MainThreadBound;
        use nsh_core::{
            ApproxTextEngine, ClipInset, ColorStop, Effects, Gradient, GradientKind,
            KeyframeAnimation, Keyframes, LayoutAnimation, LayoutCurve, LayoutTransition,
            MountBatch, MountItem, ROOT_ID, Transition, TransitionProps, ViewKind, ViewStyle,
            animation::{AnimationOp, AnimationProp, Easing, Extrapolate, Output},
            geometry::{Radians, point, px, size},
        };
        use nsh_engine::{Bundle, Engine, EngineConfig, MountSink, Policy};
        use objc2_core_foundation::{CGPoint, CGSize};
        use objc2_foundation::{NSDate, NSRunLoop, ns_string};
        use objc2_quartz_core::{CABasicAnimation, CAMediaTiming};

        use crate::mount::Mounter;

        struct IgnoreMounts;
        impl MountSink for IgnoreMounts {
            fn submit(&self, _: MountBatch) {}
        }

        let mtm = MainThreadMarker::new().expect("UIKit needs the main thread");
        let engine = Engine::start(
            EngineConfig::new(Bundle::source(String::new())),
            || ApproxTextEngine,
            IgnoreMounts,
        )
        .unwrap();
        let window = UIWindow::new(mtm);
        let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(390.0, 844.0));
        window.setFrame(bounds);
        let root = RootController::install(&window);
        window.addSubview(&root);
        window.setHidden(false);
        let surface = UIView::initWithFrame(mtm.alloc(), bounds);
        root.addSubview(&surface);
        let shared = Arc::new(MainThreadBound::new(RefCell::new(None), mtm));
        let mounter = Mounter::new(
            mtm,
            surface,
            &engine,
            shared.clone(),
            None,
            Arc::new(Policy::default().access()),
            Default::default(),
        );
        *shared.get(mtm).borrow_mut() = Some(mounter);
        let apply = |items| {
            shared
                .get(mtm)
                .borrow_mut()
                .as_mut()
                .unwrap()
                .apply(MountBatch { items });
        };
        let assert_backdrop = |expected: &UIColor| {
            assert_eq!(root.backgroundColor().as_deref(), Some(expected));
            assert_eq!(window.backgroundColor().as_deref(), Some(expected));
        };

        let id = 2;
        let light = Color::rgba(242, 242, 247, 255);
        apply(vec![
            MountItem::Create {
                id,
                kind: ViewKind::View,
            },
            MountItem::Insert {
                parent: ROOT_ID,
                child: id,
                before: None,
            },
            MountItem::Frame {
                id,
                frame: nsh_core::Bounds::new(point(px(0.0), px(0.0)), size(px(390.0), px(844.0))),
            },
            MountItem::Animation(AnimationOp::CreateValue {
                node: 1,
                value: 0.0,
            }),
            MountItem::Animation(AnimationOp::CreateInterpolate {
                node: 2,
                input: 1,
                input_range: vec![0.0, 1.0],
                output: Output::Colors(vec![Color::BLACK.0, light.0]),
                extrapolate_left: Extrapolate::Clamp,
                extrapolate_right: Extrapolate::Clamp,
                easing: Easing::Linear,
            }),
            MountItem::AnimationBindings {
                id,
                bindings: vec![(AnimationProp::BackgroundColor, 2)],
            },
        ]);
        let black = UIColor::colorWithRed_green_blue_alpha(0.0, 0.0, 0.0, 1.0);
        assert_backdrop(&black);
        apply(vec![MountItem::Animation(AnimationOp::Set {
            node: 1,
            value: 1.0,
        })]);
        let (r, g, b, a) = light.to_f64();
        assert_backdrop(&UIColor::colorWithRed_green_blue_alpha(r, g, b, a));

        apply(vec![MountItem::Animation(AnimationOp::Set {
            node: 1,
            value: 0.0,
        })]);
        assert_backdrop(&black);
        let rounded = ViewStyle {
            border_radius: px(24.0),
            ..Default::default()
        };
        let clipped = ViewStyle {
            effects: Some(Arc::new(Effects {
                clip_path: Some(ClipInset::new().inset(px(8.0)).into()),
                ..Default::default()
            })),
            ..Default::default()
        };
        let masked = ViewStyle {
            effects: Some(Arc::new(Effects {
                mask_images: vec![Gradient {
                    kind: GradientKind::Linear {
                        angle: Radians(0.0),
                    },
                    stops: [Color::BLACK, Color::TRANSPARENT]
                        .map(|color| ColorStop {
                            color,
                            position: None,
                        })
                        .to_vec(),
                    repeating: false,
                }],
                ..Default::default()
            })),
            ..Default::default()
        };
        let pulsing = ViewStyle {
            animation: Some(KeyframeAnimation::new(Keyframes::Pulse)),
            ..Default::default()
        };
        for style in [rounded, clipped, masked, pulsing] {
            apply(vec![MountItem::ViewStyle {
                id,
                style: Box::new(ViewStyle::default()),
            }]);
            assert_backdrop(&black);
            apply(vec![MountItem::ViewStyle {
                id,
                style: Box::new(style),
            }]);
            assert_backdrop(&UIColor::whiteColor());
        }
        let mut transition = Transition::default();
        transition.properties = TransitionProps(TransitionProps::OPACITY);
        transition.duration = 100.0;
        let fade_in = ViewStyle {
            transition: Some(transition),
            ..Default::default()
        };
        apply(vec![MountItem::ViewStyle {
            id,
            style: Box::new(fade_in.clone()),
        }]);
        assert_backdrop(&black);
        apply(vec![MountItem::ViewStyle {
            id,
            style: Box::new(ViewStyle {
                opacity: 0.5,
                ..Default::default()
            }),
        }]);
        apply(vec![MountItem::ViewStyle {
            id,
            style: Box::new(fade_in),
        }]);
        assert_backdrop(&UIColor::whiteColor());
        let run_animation = || {
            NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(1.0));
        };
        run_animation();
        assert_backdrop(&black);

        let incoming = 4;
        apply(vec![
            MountItem::Remove { id },
            MountItem::Delete { id },
            MountItem::LayoutAnimation(LayoutAnimation {
                create: Some(LayoutTransition::new(LayoutCurve::Linear, 100.0)),
                ..Default::default()
            }),
            MountItem::Create {
                id: incoming,
                kind: ViewKind::View,
            },
            MountItem::Frame {
                id: incoming,
                frame: nsh_core::Bounds::new(point(px(0.0), px(0.0)), size(px(390.0), px(844.0))),
            },
            MountItem::Insert {
                parent: ROOT_ID,
                child: incoming,
                before: None,
            },
            MountItem::ViewStyle {
                id: incoming,
                style: Box::new(ViewStyle {
                    background_color: Color::BLACK,
                    ..Default::default()
                }),
            },
        ]);
        assert_backdrop(&UIColor::whiteColor());
        run_animation();
        assert_backdrop(&black);
        {
            let mut mounter = shared.get(mtm).borrow_mut();
            let mounter = mounter.as_mut().unwrap();
            let layer = mounter.ui_view(incoming).unwrap().layer();
            let opacity = ns_string!("opacity");
            let viewport = size(px(390.0), px(844.0));
            for (repeat_count, speed) in [(f32::MAX, 1.0), (0.0, 0.0)] {
                let animation = CABasicAnimation::animationWithKeyPath(Some(opacity));
                animation.setDuration(1.0);
                animation.setRepeatCount(repeat_count);
                animation.setSpeed(speed);
                layer.addAnimation_forKey(&animation, Some(opacity));
                mounter.resized(viewport);
                assert_backdrop(&UIColor::whiteColor());
                assert!(mounter.frame_link_paused());
                layer.removeAnimationForKey(opacity);
                mounter.resized(viewport);
                assert_backdrop(&black);
            }
        }
        shared.get(mtm).borrow_mut().take();
    }

    #[test]
    #[ignore = "requires a UIKit main-thread harness"]
    fn embedded_appearance_keeps_a_full_screen_presenters_style() {
        let mtm = MainThreadMarker::new().expect("UIKit needs the main thread");
        let window = UIWindow::new(mtm);
        let controller = UIViewController::new(mtm);
        window.setOverrideUserInterfaceStyle(Style::Light);
        controller.setOverrideUserInterfaceStyle(Style::Light);
        window.setRootViewController(Some(&controller));
        let presenter_view = controller.view().unwrap();
        let presented = UIViewController::new(mtm);
        let shown_view = presented.view().unwrap();
        // After a full-screen presentation UIKit removes the presenting view.
        window.addSubview(&shown_view);
        assert!(presenter_view.window().is_none());
        let app = AppView::new(mtm, CGRect::ZERO, Default::default());
        shown_view.addSubview(app.view());

        set_appearance(Appearance::Dark, app.view());
        assert_eq!(app.view().overrideUserInterfaceStyle(), Style::Dark);
        assert_eq!(window.overrideUserInterfaceStyle(), Style::Light);
        assert_eq!(controller.overrideUserInterfaceStyle(), Style::Light);
        assert_eq!(presented.overrideUserInterfaceStyle(), Style::Unspecified);
    }
}
