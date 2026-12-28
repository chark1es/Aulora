//! One picture on a screen of its own, which someone can make larger.
use std::cell::{Cell, OnceCell, RefCell};

use aulora_screens::pictures::What;
use aulora_screens::view::View;
use aulora_tokens as tokens;
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, label, string};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, ns_string};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIEdgeInsets, UIFontTextStyleFootnote, UIImage,
    UIImageView, UILabel, UIScrollView, UIScrollViewContentInsetAdjustmentBehavior,
    UIScrollViewDelegate, UITapGestureRecognizer, UIView, UIViewContentMode, UIViewController,
};

use crate::app;
use crate::pick;
use crate::screen::{self, Place};

/// How much larger than the screen shows it someone can make a picture.
const LARGEST: f64 = 4.;

struct Parts {
    scroll: Retained<UIScrollView>,
    image: Retained<UIImageView>,
    /// What the picture is, and what is happening.
    words: Retained<UILabel>,
}

pub struct LookIvars {
    /// Never borrowed across a call to UIKit.
    view: RefCell<View>,
    place: Place,
    account: u64,
    what: What,
    parts: OnceCell<Parts>,
    /// While the picture is on its way.
    load: Cell<Option<u64>>,
    /// Why it isn't there.
    problem: RefCell<Option<String>>,
    /// The size of the place for it at the last layout.
    size: Cell<(f64, f64)>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraLook"]
    #[ivars = LookIvars]
    pub struct Look;

    impl Look {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
            let ivars = self.ivars();
            ivars.load.set(app::look_at(self, ivars.account, &ivars.what));
            self.say();
        }

        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            let Some(parts) = self.ivars().parts.get() else {
                return;
            };
            let size = parts.scroll.bounds().size;
            let size = (size.width, size.height);
            if self.ivars().size.replace(size) != size {
                self.fit();
            }
        }

        /// Without a parent, the screen is gone.
        #[unsafe(method(didMoveToParentViewController:))]
        fn moved(&self, parent: Option<&UIViewController>) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), didMoveToParentViewController: parent] };
            if parent.is_some() {
                return;
            }
            if let Some(load) = self.ivars().load.take() {
                app::look_away(self.ivars().account, load);
            }
        }

        /// Two taps make the picture larger, and two more small again.
        #[unsafe(method(tappedTwice:))]
        fn tapped_twice(&self, tap: &UITapGestureRecognizer) {
            let Some(parts) = self.ivars().parts.get() else {
                return;
            };
            let scroll = &parts.scroll;
            if scroll.zoomScale() > 1. {
                scroll.setZoomScale_animated(1., true);
                return;
            }
            let at = tap.locationInView(Some(&parts.image));
            let bounds = scroll.bounds().size;
            let size = NSSize::new(bounds.width / LARGEST, bounds.height / LARGEST);
            let corner = NSPoint::new(at.x - size.width / 2., at.y - size.height / 2.);
            scroll.zoomToRect_animated(NSRect::new(corner, size), true);
        }
    }

    unsafe impl NSObjectProtocol for Look {}

    unsafe impl UIScrollViewDelegate for Look {
        #[unsafe(method_id(viewForZoomingInScrollView:))]
        fn zoomed(&self, _: &UIScrollView) -> Option<Retained<UIView>> {
            self.zoomed_view()
        }

        #[unsafe(method(scrollViewDidZoom:))]
        fn zooms(&self, _: &UIScrollView) {
            self.center();
        }
    }
);

impl Look {
    pub fn new(
        view: &View,
        place: Place,
        account: u64,
        what: &What,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(LookIvars {
            view: RefCell::new(view.clone()),
            place,
            account,
            what: what.clone(),
            parts: OnceCell::new(),
            load: Cell::new(None),
            problem: RefCell::default(),
            size: Cell::new((0., 0.)),
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.dress();
        this
    }

    fn zoomed_view(&self) -> Option<Retained<UIView>> {
        let image = self.ivars().parts.get()?.image.clone();
        Some(Retained::into_super(image))
    }

    fn dress(&self) {
        let ivars = self.ivars();
        let shape = ivars.view.borrow().shape.clone();
        // Without its ending, as in Apple's own app for files. What it is stands below.
        self.setTitle(Some(&string(pick::stem(&shape.title))));
        screen::dress(&self.navigationItem(), &shape, ivars.place, self.mtm());
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        let old = self.ivars().view.borrow().clone();
        if !screen::is_same(&old.shape, &view.shape, self.ivars().place) {
            return false;
        }
        if old == *view {
            return true;
        }
        self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        self.say();
        if let Some(status) = view.status.as_ref().filter(|_| old.status != view.status) {
            self.speak(status);
        }
        true
    }

    fn speak(&self, words: &str) {
        let is_seen = self.isViewLoaded() && self.view().is_some_and(|own| own.window().is_some());
        if is_seen {
            speech::say(words, self.mtm());
        }
    }

    /// The picture is there, or why it isn't.
    pub fn loaded(&self, picture: Result<Retained<UIImage>, String>) {
        let ivars = self.ivars();
        ivars.load.set(None);
        let Some(parts) = ivars.parts.get() else {
            return;
        };
        match picture {
            Ok(picture) => {
                parts.image.setImage(Some(&picture));
                self.fit();
            }
            Err(why) => {
                self.speak(&why);
                ivars.problem.replace(Some(why));
            }
        }
        self.say();
    }

    /// What stands below the picture.
    fn say(&self) {
        let ivars = self.ivars();
        let Some(parts) = ivars.parts.get() else {
            return;
        };
        let view = ivars.view.borrow().clone();
        let state = ivars.problem.borrow().clone();
        let state = state.or_else(|| ivars.load.get().map(|_| "Loading…".to_owned()));
        let lines: Vec<String> = [view.shape.text, state, view.status]
            .into_iter()
            .flatten()
            .collect();
        parts.words.setText(Some(&string(&lines.join("\n"))));
    }

    fn build(&self) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.bg)));
        let scroll = UIScrollView::new(mtm);
        // SAFETY: the delegate is held weakly, and this controller owns the view.
        unsafe { scroll.setDelegate(Some(ProtocolObject::from_ref(self))) };
        scroll.setMaximumZoomScale(LARGEST);
        // It ends at the bars already.
        scroll.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        let image = UIImageView::new(mtm);
        image.setContentMode(UIViewContentMode::ScaleAspectFit);
        image.setIsAccessibilityElement(true, mtm);
        image.setAccessibilityLabel(Some(ns_string!("Picture")), mtm);
        scroll.addSubview(&image);
        // SAFETY: the method below has this name and takes the recognizer, which holds this
        // controller weakly.
        let tap = unsafe {
            UITapGestureRecognizer::initWithTarget_action(
                mtm.alloc(),
                Some(self),
                Some(sel!(tappedTwice:)),
            )
        };
        tap.setNumberOfTapsRequired(2);
        scroll.addGestureRecognizer(&tap);
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let words = label(ns_string!(""), small, 0, |p| p.text_muted, mtm);
        let both: [&UIView; 2] = [&scroll, &words];
        for view in both {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            root.addSubview(view);
        }
        let safe = root.safeAreaLayoutGuide();
        let (edge, gap) = (f64::from(tokens::space(4)), f64::from(tokens::space(2)));
        let limits = [
            scroll
                .topAnchor()
                .constraintEqualToAnchor(&safe.topAnchor()),
            scroll
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            scroll
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            words
                .topAnchor()
                .constraintEqualToAnchor_constant(&scroll.bottomAnchor(), gap),
            words
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), edge),
            words
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -edge),
            words
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&safe.bottomAnchor(), -gap),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let parts = Parts {
            scroll,
            image,
            words,
        };
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    /// Shows all of the picture, as large as there is place for it.
    fn fit(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let (scroll, image) = (&parts.scroll, &parts.image);
        let bounds = scroll.bounds().size;
        let Some(picture) = image.image() else { return };
        // SAFETY: this is the main thread, and nobody changes the picture.
        let size = unsafe { picture.size() };
        if size.width <= 0. || size.height <= 0. || bounds.width <= 0. || bounds.height <= 0. {
            return;
        }
        scroll.setZoomScale(1.);
        let scale = (bounds.width / size.width).min(bounds.height / size.height);
        let size = NSSize::new(size.width * scale, size.height * scale);
        image.setFrame(NSRect::new(NSPoint::new(0., 0.), size));
        scroll.setContentSize(size);
        self.center();
    }

    /// In the middle, as long as it is smaller than its place.
    fn center(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let scroll = &parts.scroll;
        let (place, size) = (scroll.bounds().size, scroll.contentSize());
        let beside = ((place.width - size.width) / 2.).max(0.);
        let above = ((place.height - size.height) / 2.).max(0.);
        scroll.setContentInset(UIEdgeInsets {
            top: above,
            left: beside,
            bottom: above,
            right: beside,
        });
    }
}
