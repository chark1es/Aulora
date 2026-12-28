//! The stacks of screens on the phone, one for each workspace. Only one is shown, and the
//! others stay as they were left, with their scroll positions and half-written text.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_ui_kit::{
    UINavigationController, UINavigationControllerDelegate, UIView, UIViewAutoresizing,
    UIViewController,
};

use crate::{speech, theme};

/// Hears that a stack has another number of screens, after the button, a swipe or the
/// list behind the button took someone back. It is a plain function, so it holds nothing.
pub type Settled = fn(workspace: u64, screens: usize);

pub struct StackIvars {
    workspace: u64,
    settled: Settled,
    /// How many screens were told last.
    told: Cell<usize>,
}

define_class!(
    // SAFETY: UINavigationController can be subclassed, and nothing here overrides what it
    // needs. No Drop.
    #[unsafe(super(UINavigationController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraStack"]
    #[ivars = StackIvars]
    pub struct Stack;

    unsafe impl NSObjectProtocol for Stack {}

    unsafe impl UINavigationControllerDelegate for Stack {
        // Not after a swipe that was let go halfway. The number decides in any case.
        #[unsafe(method(navigationController:didShowViewController:animated:))]
        fn did_show(&self, _: &UINavigationController, _: &UIViewController, _: bool) {
            let screens = self.viewControllers().count();
            let ivars = self.ivars();
            if ivars.told.replace(screens) != screens {
                (ivars.settled)(ivars.workspace, screens);
            }
        }
    }
);

impl Stack {
    pub fn new(
        workspace: u64,
        first: &UIViewController,
        settled: Settled,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(StackIvars {
            workspace,
            settled,
            told: Cell::new(1),
        });
        // SAFETY: an initializer of the superclass, with the argument that it expects.
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithRootViewController: first] };
        // SAFETY: the property is weak, and the delegate is the object itself.
        unsafe { this.setDelegate(Some(ProtocolObject::from_ref(&*this))) };
        theme::paint(&this.navigationBar(), mtm);
        this
    }
}

#[derive(Default)]
pub struct DeckIvars {
    /// Never borrowed across a call to UIKit.
    stacks: RefCell<BTreeMap<u64, Retained<Stack>>>,
    front: Cell<Option<u64>>,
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

    /// Shows the stack of a workspace, as someone left it. `make` builds one that wasn't
    /// there yet.
    pub fn show(&self, workspace: u64, make: impl FnOnce() -> Retained<Stack>) {
        let stack = self.stack(workspace).unwrap_or_else(|| {
            let stack = make();
            let mut stacks = self.ivars().stacks.borrow_mut();
            stacks.insert(workspace, stack.clone());
            stack
        });
        if self.ivars().front.get() == Some(workspace) {
            return;
        }
        let before = self.front();
        self.ivars().front.set(Some(workspace));
        if let Some(before) = before {
            put_away(&before);
        }
        self.bring_up(&stack);
    }

    /// Lets go of a workspace's stack with all that is in it, such as after someone signed
    /// out. If it was shown, nothing is, until [`Deck::show`].
    pub fn close(&self, workspace: u64) {
        let gone = self.ivars().stacks.borrow_mut().remove(&workspace);
        let Some(gone) = gone else { return };
        if self.ivars().front.get() == Some(workspace) {
            self.ivars().front.set(None);
            put_away(&gone);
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
