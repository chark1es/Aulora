//! The stacks of screens on the phone, one for each workspace. Only one is shown, and the
//! others stay as they were left, with their scroll positions and half-written text.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    NSLayoutConstraint, UIEdgeInsets, UINavigationController, UINavigationControllerDelegate,
    UIView, UIViewAutoresizing, UIViewController, UIViewControllerTransitionCoordinator,
    UIViewControllerTransitionCoordinatorContext,
};

use crate::{speech, theme, turn};

/// Hears that a stack has another number of screens, after the button, a swipe or the
/// list behind the button took someone back. It is a plain function, so it holds nothing.
pub type Settled = fn(workspace: u64, screens: usize);

pub struct StackIvars {
    workspace: u64,
    settled: Settled,
    /// How many screens the app knows of.
    known: Cell<usize>,
    /// Someone waits for the end of a transition.
    waits: Cell<bool>,
    /// The app wants another number of screens, once the transition is over. What UIKit
    /// says until then is about what was there before.
    outdated: Cell<bool>,
    /// Somebody sees it, or could if nothing lay over it.
    is_shown: Cell<bool>,
    /// What it had when UIKit said so last, or what it was given since. Never borrowed across a
    /// call to UIKit.
    latest: RefCell<Vec<Retained<UIViewController>>>,
}

define_class!(
    // SAFETY: UINavigationController can be subclassed, and the overrides call super. No Drop.
    #[unsafe(super(UINavigationController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraStack"]
    #[ivars = StackIvars]
    pub struct Stack;

    impl Stack {
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            self.ivars().is_shown.set(true);
        }

        #[unsafe(method(viewDidDisappear:))]
        fn view_did_disappear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidDisappear: animated] };
            let screens = self.viewControllers().to_vec();
            self.ivars().latest.replace(screens);
            self.ivars().is_shown.set(false);
        }
    }

    unsafe impl NSObjectProtocol for Stack {}

    unsafe impl UINavigationControllerDelegate for Stack {
        // Not after a swipe that was let go halfway. The number decides in any case.
        #[unsafe(method(navigationController:didShowViewController:animated:))]
        fn did_show(&self, _: &UINavigationController, _: &UIViewController, _: bool) {
            let screens = self.viewControllers();
            let ivars = self.ivars();
            ivars.latest.replace(screens.to_vec());
            let screens = screens.count();
            if ivars.known.replace(screens) != screens && !ivars.outdated.get() {
                (ivars.settled)(ivars.workspace, screens);
            }
        }
    }
);

impl Stack {
    /// `screens` are from the bottom up, and at least one.
    pub fn new(
        workspace: u64,
        screens: &[Retained<UIViewController>],
        settled: Settled,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(StackIvars {
            workspace,
            settled,
            known: Cell::new(screens.len()),
            waits: Cell::new(false),
            outdated: Cell::new(false),
            is_shown: Cell::new(false),
            latest: RefCell::new(screens.to_vec()),
        });
        // SAFETY: UINavigationController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setViewControllers_animated(&NSArray::from_retained_slice(screens), false);
        // SAFETY: the property is weak, and the delegate is the object itself.
        unsafe { this.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
        theme::paint(&this.navigationBar(), mtm);
        this
    }

    /// From the bottom up. During a swipe back, the top one is already missing.
    pub fn screens(&self) -> Vec<Retained<UIViewController>> {
        if self.ivars().is_shown.get() {
            self.viewControllers().to_vec()
        } else {
            // UIKit can still name the ones from before.
            self.ivars().latest.borrow().clone()
        }
    }

    /// Whether a screen comes or goes right now. Nothing may be put on the stack then, and
    /// [`Stack::after_move`] says when it is over.
    pub fn is_moving(&self) -> bool {
        let moves = self.transitionCoordinator().is_some();
        if !moves {
            self.ivars().waits.set(false);
            self.ivars().outdated.set(false);
        }
        moves
    }

    /// Has `act` run once the transition is over, also if someone let go of a swipe. The
    /// app wants `screens` then.
    pub fn after_move(&self, screens: usize, act: fn()) {
        let ivars = self.ivars();
        ivars.outdated.set(ivars.known.get() != screens);
        let Some(transition) = self.transitionCoordinator() else {
            turn::wake(act);
            return;
        };
        if ivars.waits.replace(true) {
            return;
        }
        type Context = NonNull<ProtocolObject<dyn UIViewControllerTransitionCoordinatorContext>>;
        // It holds nothing. The stack may be gone by then.
        let ended = RcBlock::new(move |_: Context| turn::wake(act));
        transition.animateAlongsideTransition_completion(None, Some(&ended));
    }

    /// Replaces the screens. With `animated`, a new one on top slides in, and one that goes
    /// slides out, but only once the stack is on the screen: until then, UIKit would gather all
    /// such changes, and let them slide in afterwards, one after the other.
    pub fn put(&self, screens: &[Retained<UIViewController>], animated: bool) {
        let ivars = self.ivars();
        let animated = animated && ivars.is_shown.get();
        ivars.known.set(screens.len());
        ivars.latest.replace(screens.to_vec());
        self.setViewControllers_animated(&NSArray::from_retained_slice(screens), animated);
        // UIKit says it by itself after a slide.
        let top = screens.last().filter(|_| !animated);
        if let Some(top) = top.and_then(|top| top.view())
            && top.window().is_some()
        {
            speech::screen_changed(&top);
        }
    }
}

/// The height of the line above every stack, in points. A finger has to hit it.
const BAR: f64 = 44.;

#[derive(Default)]
pub struct DeckIvars {
    /// Never borrowed across a call to UIKit.
    stacks: RefCell<BTreeMap<u64, Retained<Stack>>>,
    front: Cell<Option<u64>>,
    /// What stands above every stack.
    bar: RefCell<Option<Retained<UIView>>>,
}

define_class!(
    // SAFETY: UIViewController is made to be subclassed, and nothing is overridden. No Drop.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraDeck"]
    #[ivars = DeckIvars]
    pub struct Deck;

    unsafe impl NSObjectProtocol for Deck {}
);

impl Deck {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DeckIvars::default());
        // SAFETY: UIViewController's plain initializer.
        unsafe { msg_send![super(this), init] }
    }

    pub fn stack(&self, workspace: u64) -> Option<Retained<Stack>> {
        self.ivars().stacks.borrow().get(&workspace).cloned()
    }

    /// The stack that is shown.
    pub fn front(&self) -> Option<Retained<Stack>> {
        self.stack(self.ivars().front.get()?)
    }

    pub fn is_front(&self, workspace: u64) -> bool {
        self.ivars().front.get() == Some(workspace)
    }

    /// Puts one line above every stack, below the clock, or takes it away. The stacks make place
    /// for it.
    pub fn set_bar(&self, bar: Option<&UIView>) {
        let old = self.ivars().bar.replace(bar.map(|bar| bar.retain()));
        if let Some(old) = old {
            old.removeFromSuperview();
        }
        if let (Some(bar), Some(own)) = (bar, self.view()) {
            bar.setTranslatesAutoresizingMaskIntoConstraints(false);
            own.addSubview(bar);
            let limits = [
                bar.topAnchor().constraintEqualToAnchor(&own.topAnchor()),
                bar.leadingAnchor()
                    .constraintEqualToAnchor(&own.leadingAnchor()),
                bar.trailingAnchor()
                    .constraintEqualToAnchor(&own.trailingAnchor()),
                bar.bottomAnchor()
                    .constraintEqualToAnchor_constant(&own.safeAreaLayoutGuide().topAnchor(), BAR),
            ];
            let limits = NSArray::from_retained_slice(&limits);
            NSLayoutConstraint::activateConstraints(&limits, self.mtm());
        }
        let stacks: Vec<_> = self.ivars().stacks.borrow().values().cloned().collect();
        for stack in stacks {
            self.make_place(&stack);
        }
    }

    fn make_place(&self, stack: &Stack) {
        let top = if self.ivars().bar.borrow().is_some() {
            BAR
        } else {
            0.
        };
        stack.setAdditionalSafeAreaInsets(UIEdgeInsets {
            top,
            left: 0.,
            bottom: 0.,
            right: 0.,
        });
    }

    /// Takes a stack in, without showing it.
    pub fn add(&self, stack: &Retained<Stack>) {
        let workspace = stack.ivars().workspace;
        self.ivars()
            .stacks
            .borrow_mut()
            .insert(workspace, stack.clone());
        self.make_place(stack);
    }

    /// Shows the stack of a workspace, as someone left it. Nothing changes without one.
    pub fn show(&self, workspace: u64) {
        let Some(stack) = self.stack(workspace).filter(|_| !self.is_front(workspace)) else {
            return;
        };
        let before = self.front();
        self.ivars().front.set(Some(workspace));
        if let Some(before) = before {
            put_away(&before);
        }
        self.bring_up(&stack);
    }

    /// Lets go of the other stacks with all that is in them, such as after someone signed
    /// out. If one of them was shown, nothing is, until [`Deck::show`].
    pub fn retain(&self, stays: impl Fn(u64) -> bool) {
        let numbers: Vec<u64> = self.ivars().stacks.borrow().keys().copied().collect();
        for number in numbers.into_iter().filter(|number| !stays(*number)) {
            let gone = self.ivars().stacks.borrow_mut().remove(&number);
            if let Some(gone) = gone.filter(|_| self.is_front(number)) {
                self.ivars().front.set(None);
                put_away(&gone);
            }
        }
    }

    fn bring_up(&self, stack: &Stack) {
        let (Some(own), Some(view)) = (self.view(), stack.view()) else {
            return;
        };
        self.addChildViewController(stack);
        view.setFrame(own.bounds());
        view.setAutoresizingMask(
            UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
        );
        own.addSubview(&view);
        let bar = self.ivars().bar.borrow().clone();
        if let Some(bar) = bar {
            own.bringSubviewToFront(&bar);
        }
        stack.didMoveToParentViewController(Some(self));
        let top: Option<Retained<UIView>> = stack.topViewController().and_then(|top| top.view());
        speech::screen_changed(top.as_deref().unwrap_or(&view));
    }
}

/// Takes a stack off the screen, in the order that UIKit wants.
fn put_away(stack: &Stack) {
    stack.willMoveToParentViewController(None);
    if let Some(view) = stack.view() {
        view.removeFromSuperview();
    }
    stack.removeFromParentViewController();
}
