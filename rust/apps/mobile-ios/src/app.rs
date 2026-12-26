//! Process entry, the scene, and the one shared chat state.
use std::cell::RefCell;

use aulora_chat::Chat;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class};
use objc2_foundation::{NSArray, NSString};
use objc2_ui_kit::{
    UIApplication, UIApplicationDelegate, UINavigationBarAppearance, UINavigationController,
    UIResponder, UIScene, UISceneConnectionOptions, UISceneDelegate, UISceneSession,
    UIViewController, UIWindow, UIWindowScene, UIWindowSceneDelegate,
};

use crate::{chat::ChatController, directory::DirectoryController, session, theme::color};

thread_local! {
    /// Lives on the main thread, outside the scene, so drafts survive iOS
    /// disconnecting a backgrounded scene. `session` keeps a copy on disk.
    static CHAT: RefCell<Chat> = RefCell::new(Chat::default());
}

/// Runs `f` on the shared state. UIKit can call back synchronously, so never
/// call UIKit from inside `f`.
pub fn with_chat<T>(f: impl FnOnce(&mut Chat) -> T) -> T {
    CHAT.with_borrow_mut(f)
}

/// Makes `index` the selected conversation if it isn't already.
pub fn select(index: usize) -> bool {
    with_chat(|chat| {
        if chat.selected() == Some(index) {
            return true;
        }
        chat.back();
        chat.open(index)
    })
}

pub fn run() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    // Info.plist names the scene delegate, so register the class before UIKit
    // looks it up.
    let _ = SceneDelegate::class();
    let delegate = NSString::from_class(AppDelegate::class());
    UIApplication::main(None, Some(&delegate), mtm);
}

define_class!(
    // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
    #[unsafe(super(UIResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraAppDelegate"]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl UIApplicationDelegate for AppDelegate {}
);

#[derive(Default)]
struct SceneIvars {
    /// Never hold a borrow across a UIKit call.
    window: RefCell<Option<Retained<UIWindow>>>,
}

define_class!(
    // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
    #[unsafe(super(UIResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraSceneDelegate"]
    #[ivars = SceneIvars]
    struct SceneDelegate;

    impl SceneDelegate {
        // UIKit creates this object, so the ivars are set in `init`.
        #[unsafe(method_id(init))]
        fn init(this: objc2::rc::Allocated<Self>) -> Retained<Self> {
            let this = this.set_ivars(SceneIvars::default());
            // SAFETY: UIResponder's designated initializer.
            unsafe { objc2::msg_send![super(this), init] }
        }
    }

    unsafe impl NSObjectProtocol for SceneDelegate {}

    unsafe impl UISceneDelegate for SceneDelegate {
        #[unsafe(method(scene:willConnectToSession:options:))]
        fn connect(&self, scene: &UIScene, _: &UISceneSession, _: &UISceneConnectionOptions) {
            if let Some(scene) = scene.downcast_ref::<UIWindowScene>() {
                session::restore();
                let window = window(scene, self.mtm());
                self.ivars().window.replace(Some(window));
            }
        }

        #[unsafe(method(sceneDidEnterBackground:))]
        fn entered_background(&self, _: &UIScene) {
            let window = self.ivars().window.borrow().clone();
            let chat = window
                .and_then(|window| window.rootViewController())
                .and_then(|root| root.downcast::<UINavigationController>().ok())
                .and_then(|navigation| navigation.topViewController())
                .and_then(|top| top.downcast::<ChatController>().ok());
            if let Some(chat) = chat {
                chat.capture_composition();
            }
            session::save();
        }
    }

    unsafe impl UIWindowSceneDelegate for SceneDelegate {}
);

/// A navigation stack with the Ember Loam bar.
pub fn navigation(
    root: &UIViewController,
    mtm: MainThreadMarker,
) -> Retained<UINavigationController> {
    let navigation = UINavigationController::initWithRootViewController(mtm.alloc(), root);
    let appearance = UINavigationBarAppearance::new(mtm);
    appearance.configureWithOpaqueBackground();
    appearance.setBackgroundColor(Some(&color(|p| p.rail)));
    let bar = navigation.navigationBar();
    bar.setStandardAppearance(&appearance);
    bar.setCompactAppearance(Some(&appearance));
    bar.setScrollEdgeAppearance(Some(&appearance));
    navigation
}

fn window(scene: &UIWindowScene, mtm: MainThreadMarker) -> Retained<UIWindow> {
    let directory = DirectoryController::new(mtm);
    let navigation = navigation(&directory, mtm);

    // Return to the open conversation when iOS reconnects the scene.
    if let Some(index) = with_chat(|chat| chat.selected()) {
        let stack: [Retained<UIViewController>; 2] = [
            Retained::into_super(Retained::into_super(directory)),
            Retained::into_super(ChatController::new(index, String::new(), None, mtm)),
        ];
        navigation.setViewControllers_animated(&NSArray::from_retained_slice(&stack), false);
    }

    let window = UIWindow::initWithWindowScene(mtm.alloc(), scene);
    window.setBackgroundColor(Some(&color(|p| p.bg)));
    // SAFETY: any color is a valid tint.
    unsafe { window.setTintColor(Some(&color(|p| p.accent))) };
    window.setRootViewController(Some(&navigation));
    window.makeKeyAndVisible();
    window
}
