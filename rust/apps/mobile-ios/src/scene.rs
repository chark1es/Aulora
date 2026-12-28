//! The delegates that iOS talks to, and the window with everything that is open in it.
use aulora_screens::view::{Open, Typed, View};
use aulora_ui_uikit::deck::{Deck, Stack};
use aulora_ui_uikit::theme::color;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_ui_kit::{
    UIApplicationDelegate, UIPopoverArrowDirection, UIResponder, UIScene, UISceneConnectionOptions,
    UISceneDelegate, UISceneSession, UIViewController, UIWindow, UIWindowScene,
    UIWindowSceneDelegate,
};

use crate::app;
use crate::form::Form;
use crate::screen::{self, Place};
use crate::talk::Talk;

define_class!(
    // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
    #[unsafe(super(UIResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraAppDelegate"]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl UIApplicationDelegate for AppDelegate {}
);

define_class!(
    // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
    #[unsafe(super(UIResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraSceneDelegate"]
    struct SceneDelegate;

    unsafe impl NSObjectProtocol for SceneDelegate {}

    unsafe impl UISceneDelegate for SceneDelegate {
        #[unsafe(method(scene:willConnectToSession:options:))]
        fn connect(&self, scene: &UIScene, _: &UISceneSession, _: &UISceneConnectionOptions) {
            if let Some(scene) = scene.downcast_ref::<UIWindowScene>() {
                let mtm = self.mtm();
                app::start(mtm).connect(scene, mtm);
            }
        }

        #[unsafe(method(sceneDidDisconnect:))]
        fn disconnected(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.disconnect();
            }
        }

        #[unsafe(method(sceneWillEnterForeground:))]
        fn comes(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.shown(true);
            }
        }

        #[unsafe(method(sceneDidEnterBackground:))]
        fn goes(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.shown(false);
            }
        }
    }

    unsafe impl UIWindowSceneDelegate for SceneDelegate {}
);

/// Info.plist names the second one.
pub fn register() {
    let _ = SceneDelegate::class();
}

/// The stack with the list of workspaces. An account's number is never 0.
const WORKSPACES: u64 = 0;
/// The stack that lies on everything, such as for signing in.
const COVER: u64 = u64::MAX;

pub struct Window {
    window: Retained<UIWindow>,
    deck: Retained<Deck>,
}

impl Window {
    pub fn new(scene: &UIWindowScene, mtm: MainThreadMarker) -> Self {
        let deck = Deck::new(mtm);
        let window = UIWindow::initWithWindowScene(mtm.alloc(), scene);
        window.setBackgroundColor(Some(&color(|p| p.bg)));
        // SAFETY: any color is a valid tint.
        unsafe { window.setTintColor(Some(&color(|p| p.accent))) };
        window.setRootViewController(Some(&deck));
        window.makeKeyAndVisible();
        Self { window, deck }
    }

    pub fn window(&self) -> &Retained<UIWindow> {
        &self.window
    }

    /// Makes the stacks what `open` describes. `is_there` says whether an account still is.
    pub fn draw(&self, open: Open, is_there: impl Fn(u64) -> bool) {
        let Open {
            cover,
            workspaces,
            stack,
        } = open;
        let mut front = WORKSPACES;
        self.fill(WORKSPACES, &[workspaces]);
        if let Some((account, screens)) = &stack {
            self.fill(*account, screens);
            front = *account;
        }
        let covered = cover.is_some();
        if let Some(cover) = cover {
            self.fill(COVER, &[cover]);
            front = COVER;
        }
        self.deck.show(front);
        // Whatever an account showed goes with it.
        self.deck.retain(|own| match own {
            WORKSPACES => true,
            COVER => covered,
            account => is_there(account),
        });
    }

    /// Makes one stack show `views`, from the bottom up, and keeps every screen that is
    /// still the same one.
    fn fill(&self, own: u64, views: &[View]) {
        let mtm = self.deck.mtm();
        let place = |at| match (own, at) {
            (COVER, _) => Place::Cover,
            (_, 0) => Place::First,
            _ => Place::Above,
        };
        let build = |at: usize, view: &View| screen::new(view, place(at), mtm);
        let Some(stack) = self.deck.stack(own) else {
            let screens: Vec<_> = (0..).zip(views).map(|(at, view)| build(at, view)).collect();
            self.deck.add(&Stack::new(own, &screens, app::settled, mtm));
            return;
        };
        let old = stack.screens();
        let shows = |at: usize, view: &View| {
            let screen = old.get(at).filter(|screen| screen::show(screen, view));
            screen.cloned()
        };
        if stack.is_moving() {
            // Somebody may be swiping back. Only UIKit knows how that ends, so the stack
            // stays as it is until then.
            for (at, view) in views.iter().enumerate() {
                shows(at, view);
            }
            stack.after_move(views.len(), app::draw);
            return;
        }
        let mut is_new = old.len() != views.len();
        let mut screens: Vec<Retained<UIViewController>> = Vec::new();
        for (at, view) in views.iter().enumerate() {
            screens.push(shows(at, view).unwrap_or_else(|| {
                is_new = true;
                build(at, view)
            }));
        }
        if is_new {
            stack.put(&screens, own != COVER && self.deck.is_front(own));
        }
    }

    /// What the fields hold of adding a workspace.
    pub fn typed(&self) -> Option<Typed> {
        let screens = self.deck.stack(COVER)?.screens();
        let form = screens.last()?.downcast_ref::<Form>()?;
        Some(form.typed())
    }

    /// Shows a sheet that iOS has made over everything else.
    pub fn present(&self, sheet: &UIViewController) {
        let mut top: Retained<UIViewController> = Retained::into_super(self.deck.clone());
        while let Some(next) = top.presentedViewController() {
            top = next;
        }
        // An iPad shows some of them, such as the one for sharing, beside what they are about,
        // and UIKit throws if they aren't told where that is. The others have no such thing.
        let beside = sheet.popoverPresentationController();
        if let (Some(beside), Some(view)) = (beside, top.view()) {
            let size = view.bounds().size;
            let middle = NSPoint::new(size.width / 2., size.height / 2.);
            beside.setSourceView(Some(&view));
            beside.setSourceRect(NSRect::new(middle, NSSize::new(0., 0.)));
            beside.setPermittedArrowDirections(UIPopoverArrowDirection::empty());
        }
        top.presentViewController_animated_completion(sheet, true, None);
    }

    /// The conversation in front, if one is.
    pub fn talk(&self) -> Option<Retained<Talk>> {
        let top = self.deck.front()?.screens().pop()?;
        top.downcast::<Talk>().ok()
    }

    /// iOS may end the app now.
    pub fn leave(&self) {
        if let Some(talk) = self.talk() {
            talk.leave();
        }
    }
}
