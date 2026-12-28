//! The small window with one picture of a call, over other apps and over this one. iOS calls it
//! picture in picture, and has a kind of its own for calls: the app puts a view into it, and goes
//! on running as long as the call's sound does.
//!
//! There are no bindings for AVKit here, so its classes are found by their names. `sound` links it.
use std::cell::Cell;

use aulora_ui_uikit::theme::{color, label, string};
use block2::DynBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSError};
use objc2_ui_kit::{
    NSLayoutConstraint, NSTextAlignment, UIFontTextStyleFootnote, UIFontTextStyleHeadline, UILabel,
    UIView, UIViewAutoresizing, UIViewController,
};

/// What this window tells, each in the main thread.
#[derive(Clone, Copy)]
pub struct Tells {
    /// It is there now, or is gone.
    pub floats: fn(bool),
    /// It has another size.
    pub sized: fn(),
    /// Someone wants to be back in the call.
    pub back: fn(),
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraFloat"]
    #[ivars = Tells]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // The methods of AVPictureInPictureControllerDelegate. iOS calls them in the main thread.
    impl Delegate {
        #[unsafe(method(pictureInPictureControllerWillStartPictureInPicture:))]
        fn starts(&self, _: &AnyObject) {
            (self.ivars().floats)(true);
        }

        #[unsafe(method(pictureInPictureControllerDidStopPictureInPicture:))]
        fn stopped(&self, _: &AnyObject) {
            (self.ivars().floats)(false);
        }

        #[unsafe(method(pictureInPictureController:failedToStartPictureInPictureWithError:))]
        fn failed(&self, _: &AnyObject, _: &NSError) {
            (self.ivars().floats)(false);
        }

        #[unsafe(method(
            pictureInPictureController:restoreUserInterfaceForPictureInPictureStopWithCompletionHandler:
        ))]
        fn restores(&self, _: &AnyObject, done: &DynBlock<dyn Fn(Bool)>) {
            (self.ivars().back)();
            done.call((Bool::YES,));
        }
    }
);

struct HolderIvars {
    sized: fn(),
    size: Cell<CGSize>,
}

define_class!(
    // SAFETY: the override calls super, as UIView requires, and no Drop here.
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraFloatView"]
    #[ivars = HolderIvars]
    struct Holder;

    impl Holder {
        #[unsafe(method(layoutSubviews))]
        fn layout_subviews(&self) {
            // SAFETY: matches UIView's declaration.
            let _: () = unsafe { msg_send![super(self), layoutSubviews] };
            let size = self.bounds().size;
            if self.ivars().size.replace(size) != size {
                (self.ivars().sized)();
            }
        }
    }
);

pub struct Small {
    controller: Retained<AnyObject>,
    content: Retained<UIViewController>,
    holder: Retained<Holder>,
    /// Behind the picture, for whoever turns their camera off meanwhile.
    name: Retained<UILabel>,
    /// Over the picture, at its lower edge.
    words: Retained<UILabel>,
    /// The controller doesn't keep it.
    _delegate: Retained<Delegate>,
}

impl Small {
    /// `source` is what the window grows out of when someone leaves the app. Nothing on a device
    /// that has no such windows.
    pub fn new(source: &UIView, tells: Tells, mtm: MainThreadMarker) -> Option<Self> {
        // SAFETY: a class method without anything to it.
        let is_there: bool = unsafe {
            msg_send![
                class!(AVPictureInPictureController),
                isPictureInPictureSupported
            ]
        };
        if !is_there {
            return None;
        }
        // SAFETY: a UIViewController of AVKit's, in the main thread.
        let content: Retained<AnyObject> =
            unsafe { msg_send![class!(AVPictureInPictureVideoCallViewController), new] };
        let content = content.downcast::<UIViewController>().ok()?;
        let under = content.view()?;
        let whole = UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight;
        let holder = Holder::alloc(mtm).set_ivars(HolderIvars {
            sized: tells.sized,
            size: Cell::new(CGSize::new(0., 0.)),
        });
        // SAFETY: UIView's plain initializer.
        let holder: Retained<Holder> =
            unsafe { msg_send![super(holder), initWithFrame: under.bounds()] };
        holder.setAutoresizingMask(whole);
        holder.setClipsToBounds(true);
        holder.setBackgroundColor(Some(&color(|p| p.surface_3)));
        // SAFETY: a constant on every iOS.
        let style = unsafe { UIFontTextStyleHeadline };
        let name = label(&string(""), style, 2, |p| p.text, mtm);
        name.setTextAlignment(NSTextAlignment::Center);
        name.setFrame(holder.bounds());
        name.setAutoresizingMask(whole);
        holder.addSubview(&name);
        // SAFETY: as above.
        let small = unsafe { UIFontTextStyleFootnote };
        let words = label(&string(""), small, 3, |p| p.text, mtm);
        words.setBackgroundColor(Some(&color(|p| p.accent_soft)));
        words.setHidden(true);
        words.setTranslatesAutoresizingMaskIntoConstraints(false);
        // Pictures come and go below it.
        words.layer().setZPosition(1.);
        holder.addSubview(&words);
        let limits = [
            words
                .leadingAnchor()
                .constraintEqualToAnchor(&holder.leadingAnchor()),
            words
                .trailingAnchor()
                .constraintEqualToAnchor(&holder.trailingAnchor()),
            words
                .bottomAnchor()
                .constraintEqualToAnchor(&holder.bottomAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        under.addSubview(&holder);

        let delegate = Delegate::alloc(mtm).set_ivars(tells);
        // SAFETY: NSObject's plain initializer.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        // SAFETY: the initializers and setters of AVKit's classes, with the types that they expect.
        // The controller holds the delegate weakly, and `Small` keeps it.
        let controller = unsafe {
            let from: Allocated<AnyObject> =
                msg_send![class!(AVPictureInPictureControllerContentSource), alloc];
            let from: Retained<AnyObject> = msg_send![
                from,
                initWithActiveVideoCallSourceView: source,
                contentViewController: &*content,
            ];
            let controller: Allocated<AnyObject> =
                msg_send![class!(AVPictureInPictureController), alloc];
            let controller: Retained<AnyObject> =
                msg_send![controller, initWithContentSource: &*from];
            let () = msg_send![&*controller, setDelegate: &*delegate];
            controller
        };
        Some(Self {
            controller,
            content,
            holder,
            name,
            words,
            _delegate: delegate,
        })
    }

    /// Whether it opens by itself when someone leaves the app while they see the call.
    pub fn follows(&self, on: bool) {
        // SAFETY: a property of the controller.
        let () = unsafe {
            msg_send![
                &*self.controller,
                setCanStartPictureInPictureAutomaticallyFromInline: on
            ]
        };
    }

    pub fn start(&self) {
        // SAFETY: a method without anything to it. If iOS can't now, it tells the delegate.
        let () = unsafe { msg_send![&*self.controller, startPictureInPicture] };
    }

    /// Nothing happens if it isn't there.
    pub fn stop(&self) {
        // SAFETY: as above.
        let () = unsafe { msg_send![&*self.controller, stopPictureInPicture] };
    }

    /// Where the picture goes.
    pub fn view(&self) -> &UIView {
        &self.holder
    }

    pub fn name(&self, words: &str) {
        self.name.setText(Some(&string(words)));
    }

    /// Something that they have to know, such as that nobody sees them any more.
    pub fn says(&self, words: Option<&str>) {
        self.words.setText(words.map(string).as_deref());
        self.words.setHidden(words.is_none());
    }

    /// The window has the shape of the picture. iOS decides how large it is.
    pub fn shape(&self, (width, height): (u32, u32)) {
        if width > 0 && height > 0 {
            let size = CGSize::new(f64::from(width), f64::from(height));
            self.content.setPreferredContentSize(size);
        }
    }
}
