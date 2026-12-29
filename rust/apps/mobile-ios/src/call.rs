//! The screen of the call that someone is in: what is happening, who is there, and the buttons.
use std::cell::{Cell, OnceCell, RefCell};

use aulora_media::engine::TileKey;
use aulora_media::video::{PlaneSink, Planes};
use aulora_screens::calling::{Act, Call, Person};
use aulora_screens::fitting::{self, Band, Room};
use aulora_screens::seeing::{lay_out, main};
use aulora_screens::view::{Action, Typed, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{Role, color, font, label, letter, string};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, ns_string};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIAccessibilityIsSwitchControlRunning,
    UIAccessibilityIsVoiceOverRunning, UIButton, UIButtonConfiguration,
    UIContentSizeCategoryAccessibilityMedium, UIContentSizeCategoryIsAccessibilityCategory,
    UIControlEvents, UIFontTextStyle, UIFontTextStyleBody, UIFontTextStyleFootnote,
    UIFontTextStyleHeadline, UILabel, UILayoutConstraintAxis, UIScrollView,
    UIScrollViewContentInsetAdjustmentBehavior, UIStackView, UIStackViewAlignment,
    UIStackViewDistribution, UITraitEnvironment, UIUserInterfaceLayoutDirection, UIView,
    UIViewController,
};

use crate::float::{Small, Tells};
use crate::picture::Picture;
use crate::screen::{self, Place};
use crate::{app, gate, sound};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;

struct Parts {
    /// Everything that scrolls.
    scroll: Retained<UIScrollView>,
    /// What stays below that, where a thumb is.
    below: Retained<UIStackView>,
    /// The pictures of others, and how high it is.
    stage: Retained<UIView>,
    height: Retained<NSLayoutConstraint>,
    state: Retained<UILabel>,
    /// The sentences about a transcript. They stand above everything that scrolls, because nobody
    /// hears this person before they could be read.
    notice: Retained<UILabel>,
    people: Retained<UIStackView>,
    buttons: Retained<UIStackView>,
    /// Those that have no room below, such as with very large letters. They scroll.
    more: Retained<UIStackView>,
    output: Option<Retained<UIView>>,
}

type Placed = (Vec<(Act, &'static str)>, Vec<(Act, &'static str)>);

pub struct CallIvars {
    /// Never borrowed across a call to UIKit, like the next one.
    view: RefCell<View>,
    shown: RefCell<Option<Call>>,
    /// In the order of the stage.
    pictures: RefCell<Vec<(TileKey, Picture)>>,
    /// From the first picture on, if this device has such windows.
    small: OnceCell<Option<Small>>,
    /// The small window is there.
    floats: Cell<bool>,
    /// The first button is the one to talk.
    has_talk: Cell<bool>,
    /// As they are drawn: those that stay, and those that scroll.
    placed: RefCell<Placed>,
    place: Place,
    parts: OnceCell<Parts>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraCall"]
    #[ivars = CallIvars]
    pub struct CallScreen;

    impl CallScreen {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
            self.refresh();
        }

        #[unsafe(method(viewDidLayoutSubviews))]
        fn view_did_layout_subviews(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLayoutSubviews] };
            self.turn();
            self.place_buttons();
            self.arrange();
            self.say_notice();
        }

        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            self.say_notice();
            // Another screen of the same call can still have it, from before someone went back.
            let other = FLOATING.with_borrow(Clone::clone);
            if let Some(other) = other.filter(|other| !std::ptr::eq(&**other, self)) {
                other.land();
            }
            self.look();
        }

        #[unsafe(method(viewDidDisappear:))]
        fn view_did_disappear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidDisappear: animated] };
            app::notice_shown(false);
            if self.ivars().floats.get() {
                self.look();
            } else {
                app::see(&[], |_| nothing());
            }
        }
    }

    unsafe impl NSObjectProtocol for CallScreen {}
);

/// For a picture that isn't there any more.
fn nothing() -> PlaneSink {
    Box::new(|_: Planes<'_>| {})
}

thread_local! {
    /// The screen whose picture is in the small window. It lives as long as that does, also after
    /// someone has left it.
    static FLOATING: RefCell<Option<Retained<CallScreen>>> = const { RefCell::new(None) };
}

/// The one with the small window, and the one that is in front. Mostly that is the same.
fn screens() -> Vec<Retained<CallScreen>> {
    let mut all: Vec<_> = FLOATING.with_borrow(Clone::clone).into_iter().collect();
    let front = app::call_screen();
    all.extend(front.filter(|front| !all.iter().any(|own| std::ptr::eq(&**own, &**front))));
    all
}

/// A picture stands differently than before, such as after somebody turned their phone, or the
/// small window has another size.
fn turned() {
    for screen in screens() {
        screen.arrange();
    }
}

fn floats(on: bool) {
    let screen = if on {
        app::call_screen()
    } else {
        FLOATING.take()
    };
    if let Some(screen) = screen {
        screen.floats(on);
    }
}

/// The small window goes when someone is back in the app and sees the call there.
pub fn returns() {
    if let Some(screen) = app::call_screen() {
        screen.land();
    }
}

/// Follows the call for a small window whose screen isn't open any more.
pub fn follow() {
    let front = app::call_screen();
    let own = FLOATING.with_borrow(Clone::clone);
    let is_same = |own: &CallScreen| front.as_ref().is_some_and(|it| std::ptr::eq(&**it, own));
    if let Some(own) = own.filter(|own| !is_same(own)) {
        own.refresh();
    }
}

/// One person: their name, which stands out while they speak, and what they do.
fn row(person: &Person, mtm: MainThreadMarker) -> Retained<UIStackView> {
    // SAFETY: constants on every iOS.
    let (name_style, small): (&UIFontTextStyle, _) = unsafe {
        let name = if person.is_speaking {
            UIFontTextStyleHeadline
        } else {
            UIFontTextStyleBody
        };
        (name, UIFontTextStyleFootnote)
    };
    let ink: Role = if person.is_speaking {
        |p| p.accent_text
    } else {
        |p| p.text
    };
    let guest = if person.is_guest { " (guest)" } else { "" };
    let name = string(&format!("{}{guest}", person.name));
    let row = UIStackView::new(mtm);
    row.setAxis(UILayoutConstraintAxis::Vertical);
    row.addArrangedSubview(&label(&name, name_style, 0, ink, mtm));
    if !person.detail.is_empty() {
        let detail = string(&person.detail);
        row.addArrangedSubview(&label(&detail, small, 0, |p| p.text_muted, mtm));
    }
    row.setIsAccessibilityElement(true, mtm);
    row.setAccessibilityLabel(Some(&string(&person.spoken())), mtm);
    row
}

impl CallScreen {
    pub fn new(view: &View, place: Place, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CallIvars {
            view: RefCell::new(view.clone()),
            shown: RefCell::new(None),
            pictures: RefCell::default(),
            small: OnceCell::new(),
            floats: Cell::new(false),
            has_talk: Cell::new(false),
            placed: RefCell::default(),
            place,
            parts: OnceCell::new(),
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.dress();
        this
    }

    fn dress(&self) {
        let shape = self.ivars().view.borrow().shape.clone();
        self.setTitle(Some(&string(&shape.title)));
        let place = self.ivars().place;
        screen::dress(&self.navigationItem(), &shape, place, self.mtm());
    }

    /// False if `view` is another screen. A call keeps its screen when its name comes later.
    pub fn show(&self, view: &View) -> bool {
        if !view.shape.call {
            return false;
        }
        let old = self.ivars().view.replace(view.clone());
        if old.shape != view.shape {
            self.dress();
        }
        self.refresh();
        true
    }

    fn is_seen(&self) -> bool {
        self.isViewLoaded() && self.view().is_some_and(|own| own.window().is_some())
    }

    fn build(&self) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.bg)));
        // SAFETY: a constant on every iOS.
        let body = unsafe { UIFontTextStyleBody };
        let gap = f64::from(tokens::space(3));
        let column = |spacing: f64| {
            let column = UIStackView::new(mtm);
            column.setAxis(UILayoutConstraintAxis::Vertical);
            column.setSpacing(spacing);
            column
        };
        let state = label(ns_string!(""), body, 0, |p| p.accent_text, mtm);
        let notice = label(ns_string!(""), body, 0, |p| p.text, mtm);
        notice.setBackgroundColor(Some(&color(|p| p.accent_soft)));
        // Larger ones would fill a small phone, and then nobody could ever read all of it.
        // SAFETY: a constant on every iOS.
        notice.setMaximumContentSizeCategory(Some(unsafe {
            UIContentSizeCategoryAccessibilityMedium
        }));
        // An empty one takes no room.
        let above = column(0.);
        above.addArrangedSubview(&notice);
        let (people, buttons) = (column(gap), column(f64::from(tokens::space(2))));
        let more = column(f64::from(tokens::space(2)));
        more.setHidden(true);
        let all = column(f64::from(tokens::space(4)));
        // The buttons stay where a thumb is, and everything else scrolls.
        let stage = UIView::new(mtm);
        let height = stage.heightAnchor().constraintEqualToConstant(0.);
        height.setActive(true);
        stage.setHidden(true);
        let scrolls: [&UIView; 4] = [&state, &stage, &people, &more];
        for part in scrolls {
            all.addArrangedSubview(part);
        }
        let scroll = UIScrollView::new(mtm);
        // It is inside the safe area already. iOS would still make room for the bar above, take that
        // back once the list stands below it, and leave the first people scrolled away.
        scroll.setContentInsetAdjustmentBehavior(UIScrollViewContentInsetAdjustmentBehavior::Never);
        scroll.addSubview(&all);
        let output = sound::output_button(mtm);
        let below = UIStackView::new(mtm);
        below.setAxis(UILayoutConstraintAxis::Vertical);
        below.setAlignment(UIStackViewAlignment::Fill);
        below.setSpacing(f64::from(tokens::space(2)));
        if let Some(output) = &output {
            output.setAccessibilityLabel(Some(ns_string!("Where the sound goes")), mtm);
            let height = output.heightAnchor().constraintEqualToConstant(TARGET);
            height.setActive(true);
            below.addArrangedSubview(output);
        }
        below.addArrangedSubview(&buttons);
        let parts: [&UIView; 4] = [&above, &scroll, &all, &below];
        for part in parts {
            part.setTranslatesAutoresizingMaskIntoConstraints(false);
        }
        root.addSubview(&above);
        root.addSubview(&scroll);
        root.addSubview(&below);
        let safe = root.safeAreaLayoutGuide();
        let (content, frame) = (scroll.contentLayoutGuide(), scroll.frameLayoutGuide());
        let edge = f64::from(tokens::space(4));
        let nothing = above.heightAnchor().constraintEqualToConstant(0.);
        nothing.setPriority(1.);
        let limits = [
            nothing,
            above.topAnchor().constraintEqualToAnchor(&safe.topAnchor()),
            above
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), edge),
            above
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -edge),
            scroll
                .topAnchor()
                .constraintEqualToAnchor(&above.bottomAnchor()),
            scroll
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            scroll
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            scroll
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&below.topAnchor(), -gap),
            all.topAnchor()
                .constraintEqualToAnchor_constant(&content.topAnchor(), edge),
            all.bottomAnchor()
                .constraintEqualToAnchor_constant(&content.bottomAnchor(), -edge),
            all.leadingAnchor()
                .constraintEqualToAnchor_constant(&frame.leadingAnchor(), edge),
            all.trailingAnchor()
                .constraintEqualToAnchor_constant(&frame.trailingAnchor(), -edge),
            below
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), edge),
            below
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -edge),
            below
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&safe.bottomAnchor(), -gap),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        buttons.setDistribution(UIStackViewDistribution::FillEqually);
        let parts = Parts {
            scroll,
            below,
            stage,
            height,
            state,
            notice,
            people,
            buttons,
            more,
            output,
        };
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    fn refresh(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let new = app::call();
        let old = self.ivars().shown.replace(new.clone());
        let status = self.ivars().view.borrow().status.clone();
        let Some(call) = new else {
            self.land();
            return;
        };
        if !call.is_on() || !app::may_float() {
            self.land();
        }
        let state = call.question.as_ref().map(|one| one.text.clone());
        let state = state.or(call.ended.clone());
        let state = state.or_else(|| {
            // Somebody has just tried to get it back.
            let tried = status.clone().filter(|_| call.is_interrupted);
            let interrupted = call
                .is_interrupted
                .then_some("Something else has the sound now.");
            tried.or_else(|| interrupted.or(call.state).map(str::to_owned))
        });
        let state = state.or(status);
        let was = parts.state.text().map(|text| text.to_string());
        parts.state.setText(state.as_deref().map(string).as_deref());
        parts.state.setHidden(state.is_none());
        if let Some(state) = state.filter(|state| was.as_ref() != Some(state) && self.is_seen()) {
            speech::say(&state, self.mtm());
        }
        let notice = call.transcript.map(|about| {
            let lines = [Some(about.sentence), about.own_voice, about.unheard];
            lines.into_iter().flatten().collect::<Vec<_>>().join(" ")
        });
        let was = parts.notice.text().map(|text| text.to_string());
        parts
            .notice
            .setText(notice.as_deref().map(string).as_deref());
        parts.notice.setHidden(notice.is_none());
        if let Some(notice) = notice.filter(|notice| was.as_ref() != Some(notice)) {
            speech::say(&notice, self.mtm());
        }
        if old.as_ref().map(|old| &old.people) != Some(&call.people) {
            for row in parts.people.arrangedSubviews().to_vec() {
                row.removeFromSuperview();
            }
            for person in &call.people {
                parts.people.addArrangedSubview(&row(person, self.mtm()));
            }
        }
        self.show_pictures(parts, &call);
        if let Some(output) = &parts.output {
            output.setHidden(!call.is_on());
        }
        let is_other = |old: &Call| !call.keeps_buttons(old);
        if old.as_ref().is_some_and(is_other) && self.is_seen() {
            gate::changed();
        }
        self.place_buttons();
        if let Some(first) = parts.buttons.arrangedSubviews().firstObject() {
            // VoiceOver says it after the name. Nobody else needs it, with a finger on the button.
            let state = if call.is_talking { "On" } else { "Off" };
            let state = call.holds.then(|| string(state));
            first.setAccessibilityValue(state.as_deref(), self.mtm());
        }
        self.say_notice();
    }

    /// Everyone with a picture has a place. The list of people below has the others too.
    fn show_pictures(&self, parts: &Parts, call: &Call) {
        let mtm = self.mtm();
        let mut old = self.ivars().pictures.take();
        let mut new: Vec<(TileKey, Picture)> = Vec::new();
        for shown in &call.stage {
            let Some(tile) = &shown.picture else { continue };
            let known = old.iter().position(|(own, _)| own == tile);
            let picture = if let Some(at) = known {
                let (_, mut picture) = old.swap_remove(at);
                picture.show(shown);
                picture
            } else {
                let picture = Picture::new(call.account, shown, turned, mtm);
                parts.stage.addSubview(&picture.frame);
                picture
            };
            new.push((tile.clone(), picture));
        }
        for (_, gone) in old {
            gone.close();
        }
        parts.stage.setHidden(new.is_empty());
        self.ivars().pictures.replace(new);
        if let Some(small) = self.small(parts, call.can_float) {
            small.follows(call.can_float && call.is_on());
            small.name(&call.title);
            let state = call.state.filter(|_| call.is_reduced);
            small.says(state);
        }
        self.arrange();
    }

    /// It is only made once there is something for it.
    fn small(&self, parts: &Parts, is_wanted: bool) -> Option<&Small> {
        if !is_wanted {
            return self.ivars().small.get()?.as_ref();
        }
        let tells = Tells {
            floats,
            sized: turned,
            back: app::open_call,
        };
        let make = || Small::new(&parts.stage, tells, self.mtm());
        self.ivars().small.get_or_init(make).as_ref()
    }

    /// Someone wants the small window without leaving the app.
    pub fn float(&self) {
        if let Some(Some(small)) = self.ivars().small.get() {
            small.start();
        }
    }

    /// Closes it. What it had comes back once iOS says that it is gone.
    fn land(&self) {
        let small = self.ivars().small.get().and_then(Option::as_ref);
        if let Some(small) = small.filter(|_| self.ivars().floats.get()) {
            small.stop();
        }
    }

    fn floats(&self, on: bool) {
        self.ivars().floats.set(on);
        // Before the app is in the background, or the picture would begin anew there.
        app::floats(on);
        if on {
            FLOATING.set(Some(self.retain()));
        } else if !self.is_seen() {
            // Another screen may show the call now, and has to begin with pictures of its own.
            app::see(&[], |_| nothing());
        }
        self.arrange();
        if !on && let Some(front) = app::call_screen() {
            front.look();
        }
    }

    /// The small window has the one picture that matters most, and everything else stays here.
    fn share(&self) {
        let small = self.ivars().small.get().and_then(Option::as_ref);
        let small = small.filter(|_| self.ivars().floats.get());
        let pictures = self.ivars().pictures.borrow();
        let stage: Vec<_> = pictures.iter().map(|(_, own)| own.shown.clone()).collect();
        let first = small.and_then(|_| main(&stage)?.picture.clone());
        for (tile, picture) in &*pictures {
            match small.filter(|_| first.as_ref() == Some(tile)) {
                Some(small) => {
                    picture.go(small.view());
                    if let Some(shape) = picture.shape() {
                        small.shape(shape);
                    }
                }
                None => picture.come_back(),
            }
        }
    }

    /// On a phone that is held sideways, the buttons stand beside each other. One below the other
    /// they would leave no room for a picture.
    fn turn(&self) {
        let parts = self.ivars().parts.get().zip(self.view());
        let Some((parts, root)) = parts else { return };
        let CGSize { width, height } = root.bounds().size;
        let axis = if width > height {
            UILayoutConstraintAxis::Horizontal
        } else {
            UILayoutConstraintAxis::Vertical
        };
        if parts.buttons.axis() != axis {
            parts.buttons.setAxis(axis);
        }
    }

    /// Puts each picture where it belongs, and asks for them in that size.
    fn arrange(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        self.share();
        // A stage that was empty until now has no width yet. This can lead back here, before
        // anything is borrowed.
        parts.scroll.layoutIfNeeded();
        let width = parts.stage.bounds().size.width;
        // Without the space above it and below.
        let tallest = parts.scroll.bounds().size.height - 2. * f64::from(tokens::space(4));
        let direction = parts.stage.effectiveUserInterfaceLayoutDirection();
        let is_mirrored = direction == UIUserInterfaceLayoutDirection::RightToLeft;
        let height = {
            let pictures = self.ivars().pictures.borrow();
            let stage: Vec<_> = pictures.iter().map(|(_, own)| own.shown.clone()).collect();
            let (areas, height) = lay_out(&stage, width as f32, tallest as f32, tokens::space(2));
            for ((_, picture), area) in pictures.iter().zip(areas) {
                let (x, wide) = (f64::from(area.x), f64::from(area.width));
                let x = if is_mirrored { width - x - wide } else { x };
                picture.place(CGRect::new(
                    CGPoint::new(x, f64::from(area.y)),
                    CGSize::new(wide, f64::from(area.height)),
                ));
            }
            f64::from(height)
        };
        // Another height leads to another layout, and that comes back here.
        if parts.height.constant() != height {
            parts.height.setConstant(height);
        }
        self.look();
    }

    /// Tells the engine what is on the screen. Before the first layout nothing has a size.
    fn look(&self) {
        let is_seen = self.is_seen();
        if !is_seen && !self.ivars().floats.get() {
            return;
        }
        // SAFETY: a plain number of the traits that this screen has.
        let scale = unsafe { self.traitCollection().displayScale() }.max(1.);
        let pictures = self.ivars().pictures.borrow();
        let wanted = pictures.iter().filter_map(|(tile, picture)| {
            let small = self.ivars().small.get().and_then(Option::as_ref);
            let place: &UIView = match small.filter(|_| picture.is_away()) {
                Some(small) => small.view(),
                None if is_seen => &picture.frame,
                None => return None,
            };
            let CGSize { width, height } = place.bounds().size;
            let pixels = |points: f64| (points * scale).ceil() as u32;
            (width > 0.).then(|| (tile.clone(), (pixels(width), pixels(height))))
        });
        let wanted: Vec<_> = wanted.collect();
        app::see(&wanted, |tile| {
            let mut pictures = pictures.iter();
            let found = pictures.find(|(own, _)| own == tile);
            found.map_or_else(nothing, |(_, own)| own.sink())
        });
    }

    /// Nobody hears this person before the sentences have stood on the screen for a while, all of
    /// them.
    pub fn say_notice(&self) {
        app::notice_shown(self.is_seen() && self.can_be_read());
    }

    pub(crate) fn can_be_read(&self) -> bool {
        let parts = self.ivars().parts.get();
        let Some(parts) = parts.filter(|_| !gate::is_hidden()) else {
            return false;
        };
        let notice = &parts.notice;
        let window = notice.window().filter(|_| !notice.isHidden());
        let Some(window) = window else { return false };
        // A sheet of iOS lies over all of it.
        let root = window.rootViewController();
        if root.is_some_and(|root| root.presentedViewController().is_some()) {
            return false;
        }
        let own = notice.bounds();
        let place = notice.convertRect_toView(own, None);
        let any = CGSize::new(own.size.width, f64::from(f32::MAX));
        let needed = notice.sizeThatFits(any).height;
        let band = |top: f64, height: f64| Band {
            top: top as f32,
            bottom: (top + height) as f32,
        };
        let covered = gate::covered();
        let seen = band(covered, window.bounds().size.height - covered);
        fitting::can_be_read(band(place.origin.y, place.size.height), needed as f32, seen)
    }

    /// Whether somebody has chosen one of the largest sizes.
    fn has_large_letters(&self) -> bool {
        // SAFETY: a plain getter, on the main thread.
        let size = unsafe { self.traitCollection().preferredContentSizeCategory() };
        UIContentSizeCategoryIsAccessibilityCategory(&size)
    }

    /// Puts each button where it has room. Everything depends on the size of the window and of the
    /// letters, so it is looked at again after each layout, and changes only with those.
    fn place_buttons(&self) {
        /// Above and below the words of a button.
        const AROUND: f64 = 14.;
        let Some((parts, root)) = self.ivars().parts.get().zip(self.view()) else {
            return;
        };
        let call = self.ivars().shown.borrow().clone();
        let Some(call) = call else { return };
        // SAFETY: a constant on every iOS, and a plain number.
        let line = unsafe { font(UIFontTextStyleBody).lineHeight() };
        let CGSize { width, height } = root.bounds().size;
        let edges = root.safeAreaInsets();
        let gap = f64::from(tokens::space(2));
        let placed = call.placed_buttons(Room {
            height: (height - edges.top - edges.bottom) as f32,
            button: ((line + AROUND).max(TARGET) + gap) as f32,
            is_wide: width > height,
            is_large: self.has_large_letters(),
        });
        let old = self.ivars().placed.replace(placed.clone());
        if old == placed {
            return;
        }
        let (fixed, rest) = placed;
        // Where the sound goes belongs to the others.
        if let Some(output) = &parts.output {
            let is_there = |stack: &UIStackView| {
                let own = output.superview();
                own.is_some_and(|own| std::ptr::eq(&*own, &**stack as &UIView))
            };
            let place = if rest.is_empty() {
                &parts.below
            } else {
                &parts.more
            };
            if !is_there(place) {
                output.removeFromSuperview();
                place.insertArrangedSubview_atIndex(output, 0);
            }
        }
        self.show_buttons(parts, &call, fixed);
        for button in parts.more.arrangedSubviews().to_vec() {
            if button.downcast_ref::<UIButton>().is_some() {
                button.removeFromSuperview();
            }
        }
        parts.more.setHidden(rest.is_empty());
        for (act, name) in rest {
            let button = self.button(&call, act, name, false);
            parts.more.addArrangedSubview(&button);
        }
    }

    /// The button is held for as long as somebody talks. A screen reader and a switch can't hold
    /// one, so with those each press turns it around.
    fn hold_to_talk(button: &UIButton, account: u64, mtm: MainThreadMarker) {
        let act =
            move |on: bool| app::act(&Action::Call(account, Act::Talk(on)), &Typed::default());
        let presses =
            || UIAccessibilityIsVoiceOverRunning() || UIAccessibilityIsSwitchControlRunning();
        let down = move || {
            if !presses() {
                act(true);
            }
        };
        let up = move || {
            let talks = app::call().is_some_and(|call| call.is_talking);
            act(presses() && !talks);
        };
        let lost = move || act(false);
        let ways: [(UIControlEvents, Box<dyn Fn()>); 3] = [
            (UIControlEvents::TouchDown, Box::new(down)),
            (UIControlEvents::TouchUpInside, Box::new(up)),
            (
                UIControlEvents::TouchUpOutside | UIControlEvents::TouchCancel,
                Box::new(lost),
            ),
        ];
        for (when, does) in ways {
            button.addAction_forControlEvents(&action("", None, does, mtm), when);
        }
    }

    fn show_buttons(&self, parts: &Parts, call: &Call, new: Vec<(Act, &'static str)>) {
        // The one to talk stays, because a finger can be on it.
        let is_talk = |all: &[(Act, &str)]| matches!(all.first(), Some((Act::Talk(_), _)));
        let had_talk = self.ivars().has_talk.replace(is_talk(&new));
        let keeps = usize::from(had_talk && is_talk(&new));
        for button in parts
            .buttons
            .arrangedSubviews()
            .to_vec()
            .into_iter()
            .skip(keeps)
        {
            button.removeFromSuperview();
        }
        for (at, (act, name)) in new.into_iter().enumerate().skip(keeps) {
            let button = self.button(call, act, name, at == 0);
            parts.buttons.addArrangedSubview(&button);
        }
    }

    /// The first one is what someone needs in a hurry.
    fn button(
        &self,
        call: &Call,
        act: Act,
        name: &'static str,
        is_first: bool,
    ) -> Retained<UIButton> {
        let mtm = self.mtm();
        let look = if is_first {
            let look = UIButtonConfiguration::filledButtonConfiguration(mtm);
            look.setBaseBackgroundColor(Some(&color(|p| p.accent)));
            look.setBaseForegroundColor(Some(&color(|p| p.on_accent)));
            look
        } else {
            let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
            let ink: Role = if act == Act::Leave {
                |p| p.danger
            } else {
                |p| p.accent_text
            };
            look.setBaseForegroundColor(Some(&color(ink)));
            look
        };
        letter(&look);
        let button = if matches!(act, Act::Talk(_)) {
            look.setTitle(Some(&string(name)));
            let button = UIButton::buttonWithConfiguration_primaryAction(&look, None);
            Self::hold_to_talk(&button, call.account, mtm);
            button
        } else {
            let does = Action::Call(call.account, act);
            let tap = move || app::act(&does, &Typed::default());
            let tap = action(name, None, tap, mtm);
            UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap))
        };
        let height = button.heightAnchor();
        let height = height.constraintGreaterThanOrEqualToConstant(TARGET);
        height.setActive(true);
        button
    }
}
