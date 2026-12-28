//! A day of a card, in the calendar of iOS.
use std::cell::RefCell;

use aulora_screens::board::{day_of, start_of};
use aulora_screens::view::View;
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::theme::{color, string};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSDate, NSTimeZone};
use objc2_ui_kit::{
    NSLayoutConstraint, UIBarButtonItem, UIDatePicker, UIDatePickerMode, UIDatePickerStyle,
    UIViewController,
};

use crate::app;

pub struct DayIvars {
    view: RefCell<View>,
    calendar: Retained<UIDatePicker>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraDay"]
    #[ivars = DayIvars]
    pub struct Day;

    impl Day {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
        }
    }

    unsafe impl NSObjectProtocol for Day {}
);

impl Day {
    pub fn new(view: &View, first: &str, mtm: MainThreadMarker) -> Retained<Self> {
        let calendar = UIDatePicker::new(mtm);
        calendar.setDatePickerMode(UIDatePickerMode::Date);
        calendar.setPreferredDatePickerStyle(UIDatePickerStyle::Inline);
        // The days of a card are in UTC, so that everyone sees the same one.
        calendar.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
        if let Some(at) = start_of(first) {
            calendar.setDate(&NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.));
        }
        let this = Self::alloc(mtm).set_ivars(DayIvars {
            view: RefCell::new(view.clone()),
            calendar,
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setTitle(Some(&string(&view.shape.title)));
        // Also for the day that is chosen already, which a tap on it wouldn't report.
        let done = action("Done", None, weakly(&*this, Self::choose), mtm);
        let done = UIBarButtonItem::initWithPrimaryAction(mtm.alloc(), Some(&done));
        this.navigationItem().setRightBarButtonItem(Some(&done));
        this
    }

    /// False if `view` is another screen.
    pub fn show(&self, view: &View) -> bool {
        self.ivars().view.borrow().shape == view.shape
    }

    fn choose(&self) {
        let at = self.ivars().calendar.date().timeIntervalSince1970();
        app::choose_day(&day_of((at * 1000.) as i64));
    }

    fn build(&self) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.surface_1)));
        let calendar = &self.ivars().calendar;
        // SAFETY: a plain setter, and a view takes any color.
        unsafe { calendar.setTintColor(Some(&color(|p| p.accent))) };
        calendar.setTranslatesAutoresizingMaskIntoConstraints(false);
        root.addSubview(calendar);
        let (safe, edge) = (root.safeAreaLayoutGuide(), f64::from(tokens::space(4)));
        let limits = [
            calendar
                .topAnchor()
                .constraintEqualToAnchor_constant(&safe.topAnchor(), edge),
            calendar
                .centerXAnchor()
                .constraintEqualToAnchor(&safe.centerXAnchor()),
            // It ends the app if it is narrower than its days.
            calendar
                .widthAnchor()
                .constraintLessThanOrEqualToAnchor(&safe.widthAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
    }
}
