//! The delegates that iOS talks to, and the window with everything that is open in it.
use std::cell::RefCell;

use aulora_screens::calling::Ringing;
use aulora_screens::view::{Action, Open, Typed, View};
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::deck::{Deck, Stack};
use aulora_ui_uikit::theme::{color, letter};
use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSError, NSPoint, NSRect, NSSet, NSSize, ns_string,
};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIApplication, UIApplicationDelegate,
    UIBackgroundFetchResult, UIButton, UIButtonConfiguration, UIOpenURLContext,
    UIPopoverArrowDirection, UIResponder, UIScene, UISceneActivationState,
    UISceneConnectionOptions, UISceneDelegate, UISceneSession, UIView, UIViewAutoresizing,
    UIViewController, UIWindow, UIWindowScene, UIWindowSceneDelegate,
};

use crate::app;
use crate::call::CallScreen;
use crate::form::Form;
use crate::gate::{self, Guarded};
use crate::notices;
use crate::ring::Card;
use crate::screen::{self, Place};
use crate::sound::Bell;
use crate::talk::Talk;
use crate::touches;

define_class!(
    // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
    #[unsafe(super(UIResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraAppDelegate"]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl UIApplicationDelegate for AppDelegate {
        #[unsafe(method(application:didFinishLaunchingWithOptions:))]
        fn started(&self, _: &UIApplication, _: Option<&AnyObject>) -> bool {
            notices::begin();
            true
        }

        #[unsafe(method(application:didRegisterForRemoteNotificationsWithDeviceToken:))]
        fn found(&self, _: &UIApplication, token: &NSData) {
            notices::found(Some(token.to_vec()));
        }

        /// Only with the mode `remote-notification` in Info.plist.
        #[unsafe(method(application:didReceiveRemoteNotification:fetchCompletionHandler:))]
        fn is_told(
            &self,
            _: &UIApplication,
            about: &NSDictionary,
            told: &DynBlock<dyn Fn(UIBackgroundFetchResult)>,
        ) {
            notices::silent(about, told, self.mtm());
        }

        #[unsafe(method(application:didFailToRegisterForRemoteNotificationsWithError:))]
        fn lost(&self, _: &UIApplication, _: &NSError) {
            notices::found(None);
        }
    }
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
        fn connect(&self, scene: &UIScene, _: &UISceneSession, how: &UISceneConnectionOptions) {
            if let Some(scene) = scene.downcast_ref::<UIWindowScene>() {
                let mtm = self.mtm();
                let app = app::start(mtm);
                // iOS can start it without showing it, and takes its picture then too.
                let is_hidden = scene.activationState() == UISceneActivationState::Background;
                if !is_hidden {
                    app.comes();
                }
                app.connect(scene, mtm);
                if is_hidden {
                    app.hides_in_background();
                }
                // A link that started the app comes only here. Apple says that this is never
                // null, and without a link it is. The binding believes Apple, and ends the app.
                // SAFETY: the property's own type, with room for null.
                let links: Option<Retained<NSSet<UIOpenURLContext>>> =
                    unsafe { msg_send![how, URLContexts] };
                if let Some(links) = links {
                    follow(&links);
                }
            }
        }

        #[unsafe(method(scene:openURLContexts:))]
        fn opened(&self, _: &UIScene, links: &NSSet<UIOpenURLContext>) {
            follow(links);
        }

        #[unsafe(method(sceneDidDisconnect:))]
        fn disconnected(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.disconnect();
            }
        }

        /// Before the first frame that somebody sees.
        #[unsafe(method(sceneWillEnterForeground:))]
        fn comes(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.hides(false);
                app.shown(true);
            }
        }

        /// Also after the app was never away, such as when the app switcher only opened.
        #[unsafe(method(sceneDidBecomeActive:))]
        fn is_in_front(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.is_in_front();
            }
        }

        /// The app switcher shows the window itself for as long as it isn't closed, and only later
        /// a picture of it. iOS doesn't say what has come: it can be a question of the system too.
        #[unsafe(method(sceneWillResignActive:))]
        fn is_left(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.hides(true);
            }
        }

        #[unsafe(method(sceneDidEnterBackground:))]
        fn goes(&self, _: &UIScene) {
            if let Some(app) = app::running() {
                app.shown(false);
                // Last, because iOS takes its picture after this.
                app.hides_in_background();
            }
        }
    }

    unsafe impl UIWindowSceneDelegate for SceneDelegate {}
);

/// Any app can open any link with this app's scheme. The client decides what it means.
fn follow(links: &NSSet<UIOpenURLContext>) {
    // iOS opens one at a time.
    let link = links.allObjects().firstObject();
    let address = link.and_then(|link| link.URL().absoluteString());
    if let Some(address) = address {
        app::opened(address.to_string());
    }
}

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
    /// What the line above everything says, with the account of its call.
    line: RefCell<Option<(u64, String)>>,
    /// The call that rings, over everything, and its sound.
    card: RefCell<Option<Card>>,
    bell: RefCell<Option<Bell>>,
    /// Lies over everything but that card while the app hides itself.
    shade: RefCell<Option<Retained<UIView>>>,
}

impl Window {
    pub fn new(scene: &UIWindowScene, mtm: MainThreadMarker) -> Self {
        let deck = Deck::new(mtm);
        let window: Retained<UIWindow> = Retained::into_super(Guarded::new(scene, mtm));
        window.setBackgroundColor(Some(&color(|p| p.bg)));
        // SAFETY: any color is a valid tint.
        unsafe { window.setTintColor(Some(&color(|p| p.accent))) };
        window.setRootViewController(Some(&deck));
        window.makeKeyAndVisible();
        Self {
            window,
            deck,
            line: RefCell::new(None),
            card: RefCell::new(None),
            bell: RefCell::new(None),
            shade: RefCell::new(None),
        }
    }

    /// Covers everything in the window, except for a call that rings. It is no screen of the deck,
    /// so whatever is open stays open.
    pub fn cover(&self) {
        let old = self.shade.borrow().clone();
        let shade = old.unwrap_or_else(|| {
            let shade = UIView::new(self.deck.mtm());
            shade.setBackgroundColor(Some(&color(|p| p.bg)));
            shade.setFrame(self.window.bounds());
            shade.setAutoresizingMask(
                UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
            );
            self.window.addSubview(&shade);
            shade
        });
        // A sheet can have come since.
        self.window.bringSubviewToFront(&shade);
        self.shade.replace(Some(shade));
        if let Some(card) = &*self.card.borrow() {
            card.paint();
        }
    }

    pub fn uncover(&self) {
        if let Some(shade) = self.shade.take() {
            shade.removeFromSuperview();
        }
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
        let before = self.top();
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
        let is_other = |(before, now): (Retained<UIViewController>, Retained<_>)| before != now;
        if before.zip(self.top()).is_some_and(is_other) {
            gate::changed();
        }
    }

    /// The screen that somebody sees.
    fn top(&self) -> Option<Retained<UIViewController>> {
        self.deck.front()?.screens().pop()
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

    /// Shows a line about a call above everything else, or takes it away. A tap opens the call.
    pub fn show_line(&self, line: Option<(u64, String)>) {
        if *self.line.borrow() == line {
            return;
        }
        touches::everything_moves();
        self.line.replace(line.clone());
        let mtm = self.deck.mtm();
        let bar = line.map(|(account, words)| {
            let open = move || app::act(&Action::OpenCall(account), &Typed::default());
            let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
            look.setBaseForegroundColor(Some(&color(|p| p.on_accent)));
            letter(&look);
            let tap = action(&words, None, open, mtm);
            let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
            button.setAccessibilityHint(Some(ns_string!("Opens the call")), mtm);
            button.setTranslatesAutoresizingMaskIntoConstraints(false);
            let bar = UIView::new(mtm);
            bar.setBackgroundColor(Some(&color(|p| p.accent)));
            bar.addSubview(&button);
            let limits = [
                button
                    .bottomAnchor()
                    .constraintEqualToAnchor(&bar.bottomAnchor()),
                button
                    .topAnchor()
                    .constraintEqualToAnchor(&bar.safeAreaLayoutGuide().topAnchor()),
                button
                    .leadingAnchor()
                    .constraintEqualToAnchor(&bar.leadingAnchor()),
                button
                    .trailingAnchor()
                    .constraintEqualToAnchor(&bar.trailingAnchor()),
            ];
            NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
            bar
        });
        self.deck.set_bar(bar.as_deref());
    }

    /// Shows the call that rings over everything else, or takes it away.
    pub fn show_ringing(&self, ringing: Option<&Ringing>) {
        let is_loud = ringing.is_some_and(|ringing| ringing.makes_sound);
        if is_loud != self.bell.borrow().is_some() {
            // The old one ends first.
            drop(self.bell.take());
            self.bell.replace(is_loud.then(Bell::ring));
        }
        gate::rings(ringing.map(|ringing| (ringing.account, ringing.call.clone())));
        let old = self.card.take();
        let card = match (old, ringing) {
            (Some(old), Some(ringing)) if old.shows(ringing) => {
                old.paint();
                Some(old)
            }
            (old, ringing) => {
                if let Some(old) = old {
                    old.close();
                }
                ringing.map(|ringing| Card::new(ringing, &self.window))
            }
        };
        self.card.replace(card);
    }

    /// The call's own screen, if it is in front.
    pub fn call(&self) -> Option<Retained<CallScreen>> {
        let top = self.deck.front()?.screens().pop()?;
        top.downcast::<CallScreen>().ok()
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
