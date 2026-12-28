//! Text, fields and buttons, in a column that scrolls.
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use aulora_screens::aim;
use aulora_screens::view::{Action, Button, Kind, Typed, View};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::{action, weakly};
use aulora_ui_uikit::theme::{Role, color, font, label, letter, string};
use aulora_ui_uikit::{input, speech};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSString, ns_string};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIButton, UIButtonConfiguration,
    UIContentSizeCategoryAdjusting, UIFontTextStyleBody, UIFontTextStyleSubheadline,
    UIKeyboardType, UILabel, UILayoutConstraintAxis, UIReturnKeyType, UIScrollView,
    UIScrollViewDelegate, UIScrollViewKeyboardDismissMode, UIStackView,
    UITextAutocapitalizationType, UITextAutocorrectionType, UITextBorderStyle, UITextContentType,
    UITextContentTypeName, UITextContentTypeNewPassword, UITextContentTypeOneTimeCode,
    UITextContentTypePassword, UITextContentTypeURL, UITextContentTypeUsername, UITextField,
    UITextFieldDelegate, UIView, UIViewController,
};

use crate::app;
use crate::play::Player;
use crate::screen::{self, Place};
use crate::touches::{self, Aimed, Instead, Touches};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The height of the controls for a sound, in points.
const SOUND: f64 = 200.;

struct Parts {
    /// Everything, one below the other.
    column: Retained<UIStackView>,
    touches: Touches,
    text: Retained<UILabel>,
    fields: Vec<(Kind, Retained<UITextField>)>,
    status: Retained<UILabel>,
    bar: Retained<UIStackView>,
    /// Never borrowed across a call to UIKit.
    buttons: RefCell<Vec<(Button, Retained<UIButton>)>>,
}

pub struct FormIvars {
    /// Never borrowed across a call to UIKit.
    view: RefCell<View>,
    place: Place,
    parts: OnceCell<Parts>,
    /// If something plays here.
    player: OnceCell<Rc<Player>>,
    /// Whether it was on the screen before.
    was_seen: Cell<bool>,
}

define_class!(
    // SAFETY: overrides call super where UIKit requires it, and no Drop here.
    #[unsafe(super(UIViewController))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraForm"]
    #[ivars = FormIvars]
    pub struct Form;

    impl Form {
        #[unsafe(method(viewDidLoad))]
        fn view_did_load(&self) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidLoad] };
            self.build();
            self.fill();
        }

        /// The keyboard comes by itself where there is something to type, but not again when
        /// someone comes back.
        #[unsafe(method(viewDidAppear:))]
        fn view_did_appear(&self, animated: bool) {
            // SAFETY: matches UIViewController's declaration.
            let _: () = unsafe { msg_send![super(self), viewDidAppear: animated] };
            if self.ivars().was_seen.replace(true) {
                return;
            }
            let mut fields = self.fields().iter().map(|(_, field)| field);
            let empty = fields.find(|field| text_of(field).is_empty());
            if let Some(field) = empty {
                field.becomeFirstResponder();
            }
        }
    }

    unsafe impl NSObjectProtocol for Form {}

    unsafe impl UIScrollViewDelegate for Form {
        #[unsafe(method(scrollViewWillBeginDragging:))]
        fn scrolls(&self, _: &UIScrollView) {
            self.has_gone();
        }

        #[unsafe(method(scrollViewDidEndDragging:willDecelerate:))]
        fn let_go(&self, _: &UIScrollView, _: bool) {
            self.has_gone();
        }

        #[unsafe(method(scrollViewDidEndDecelerating:))]
        fn rests(&self, _: &UIScrollView) {
            self.has_gone();
        }
    }

    unsafe impl UITextFieldDelegate for Form {
        /// Goes to the next field, and from the last one on.
        #[unsafe(method(textFieldShouldReturn:))]
        fn entered(&self, field: &UITextField) -> bool {
            self.go_on(field);
            false
        }
    }
);

fn text_of(field: &UITextField) -> String {
    field
        .text()
        .map_or_else(String::new, |text| text.to_string())
}

/// Tells the keyboard and the password manager what a field is for.
fn prepare(field: &UITextField, kind: Kind) {
    // SAFETY: constants on every iOS.
    let (keyboard, content): (_, Option<&UITextContentType>) = unsafe {
        match kind {
            Kind::Address => (UIKeyboardType::URL, Some(UITextContentTypeURL)),
            Kind::Invite => (UIKeyboardType::URL, None),
            // It stands above a list instead.
            Kind::Search | Kind::SearchCards | Kind::SearchNotes | Kind::Find | Kind::FindFile => {
                (UIKeyboardType::Default, None)
            }
            // The name by which a password is saved.
            Kind::Email => (
                UIKeyboardType::EmailAddress,
                Some(UITextContentTypeUsername),
            ),
            Kind::Password | Kind::CurrentPassword => {
                (UIKeyboardType::Default, Some(UITextContentTypePassword))
            }
            Kind::NewPassword | Kind::ChangedPassword => {
                (UIKeyboardType::Default, Some(UITextContentTypeNewPassword))
            }
            Kind::Name => (UIKeyboardType::Default, Some(UITextContentTypeName)),
            Kind::Workspace => (UIKeyboardType::Default, None),
            // Nobody's password manager has it.
            Kind::SetupToken => (UIKeyboardType::ASCIICapable, None),
            // A backup code has letters too.
            Kind::Code => (
                UIKeyboardType::ASCIICapable,
                Some(UITextContentTypeOneTimeCode),
            ),
        }
    };
    input::set_keyboard(field, keyboard);
    input::set_content(field, content);
    input::set_secret(field, kind.is_secret());
    input::set_correction(field, UITextAutocorrectionType::No);
    let capitals = match kind {
        Kind::Name | Kind::Workspace => UITextAutocapitalizationType::Words,
        _ => UITextAutocapitalizationType::None,
    };
    input::set_capitals(field, capitals);
}

impl Aimed for Form {
    fn stands(&self) -> Vec<aim::Place> {
        let Some(parts) = self.ivars().parts.get() else {
            return vec![];
        };
        let buttons = parts.buttons.borrow().clone();
        touches::page(&parts.column, &buttons)
    }

    fn instead(&self, id: i64) -> Instead {
        let parts = self.ivars().parts.get();
        let buttons = parts.map(|parts| parts.buttons.borrow().clone());
        Instead {
            tap: buttons.and_then(|buttons| touches::button(id, &buttons)),
            ..Instead::default()
        }
    }
}

impl Form {
    pub fn new(view: &View, place: Place, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FormIvars {
            view: RefCell::new(view.clone()),
            place,
            parts: OnceCell::new(),
            player: OnceCell::new(),
            was_seen: Cell::new(false),
        });
        // SAFETY: UIViewController's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.dress();
        this
    }

    fn dress(&self) {
        let shape = self.ivars().view.borrow().shape.clone();
        self.setTitle(Some(&string(&shape.title)));
        screen::dress(
            &self.navigationItem(),
            &shape,
            self.ivars().place,
            self.mtm(),
        );
    }

    fn fields(&self) -> &[(Kind, Retained<UITextField>)] {
        let parts = self.ivars().parts.get();
        parts.map_or(&[], |parts| &parts.fields)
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
        self.fill();
        let is_seen = self.isViewLoaded() && self.view().is_some_and(|own| own.window().is_some());
        if let Some(status) = view
            .status
            .as_ref()
            .filter(|_| is_seen && old.status != view.status)
        {
            speech::say(status, self.mtm());
        }
        true
    }

    /// What the fields hold. Text that is still being composed is taken as it is.
    pub fn typed(&self) -> Typed {
        let mut typed = Typed::default();
        for (kind, field) in self.fields() {
            input::end_composition(field);
            typed.put(*kind, text_of(field));
        }
        typed
    }

    /// Someone is done with a field.
    fn go_on(&self, field: &UITextField) {
        let mut after = self.fields().iter().map(|(_, own)| own);
        after.find(|own| own.isEqual(Some(field)));
        if let Some(next) = after.next() {
            next.becomeFirstResponder();
            return;
        }
        let view = self.ivars().view.borrow().clone();
        let main = view.shape.buttons.iter().find(|button| button.main);
        if let Some(main) = main.filter(|_| !view.busy) {
            self.act(&main.action);
        }
    }

    /// Somebody scrolls, or has.
    fn has_gone(&self) {
        if let Some(parts) = self.ivars().parts.get() {
            parts.touches.moved();
        }
    }

    fn act(&self, action: &Action) {
        app::act(action, &self.typed());
    }

    fn build(&self) {
        let mtm = self.mtm();
        // SAFETY: constants on every iOS.
        let (body, small) = unsafe { (UIFontTextStyleBody, UIFontTextStyleSubheadline) };
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setSpacing(f64::from(tokens::space(3)));
        let mut limits = Vec::new();
        if self.ivars().view.borrow().shape.plays.is_some() {
            self.add_player(&column, &mut limits);
        }
        let empty = ns_string!("");
        let text = label(empty, body, 0, |p| p.text, mtm);
        column.addArrangedSubview(&text);

        let kinds = self.ivars().view.borrow().shape.fields.clone();
        let mut fields = Vec::new();
        for (at, kind) in kinds.iter().enumerate() {
            let name = string(kind.label());
            let above = label(&name, small, 0, |p| p.text_muted, mtm);
            // The field says it too.
            above.setIsAccessibilityElement(false, mtm);
            column.addArrangedSubview(&above);
            column.setCustomSpacing_afterView(f64::from(tokens::space(1)), &above);
            let field = UITextField::new(mtm);
            prepare(&field, *kind);
            field.setBorderStyle(UITextBorderStyle::RoundedRect);
            field.setFont(Some(&font(body)));
            field.setAdjustsFontForContentSizeCategory(true);
            field.setTextColor(Some(&color(|p| p.text)));
            field.setBackgroundColor(Some(&color(|p| p.surface_1)));
            field.setAccessibilityLabel(Some(&name), mtm);
            field.setText(Some(&string(&app::typed(*kind))));
            let key = if at + 1 == kinds.len() {
                UIReturnKeyType::Go
            } else {
                UIReturnKeyType::Next
            };
            input::set_return_key(&field, key);
            // UIKit holds it weakly.
            field.setDelegate(Some(ProtocolObject::from_ref(self)));
            limits.push(
                field
                    .heightAnchor()
                    .constraintGreaterThanOrEqualToConstant(TARGET),
            );
            column.addArrangedSubview(&field);
            if kind.is_secret() {
                column.addArrangedSubview(&reveal(&field, mtm));
            }
            fields.push((*kind, field));
        }
        // Between the fields and the buttons, where someone looks after a tap.
        let status = label(empty, body, 0, |p| p.accent_text, mtm);
        column.addArrangedSubview(&status);
        let bar = UIStackView::new(mtm);
        bar.setAxis(UILayoutConstraintAxis::Vertical);
        bar.setSpacing(f64::from(tokens::space(2)));
        column.addArrangedSubview(&bar);

        self.place(&column, limits);
        let parts = Parts {
            touches: Touches::on(self, &column, mtm),
            column,
            text,
            fields,
            status,
            bar,
            buttons: RefCell::default(),
        };
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "viewDidLoad runs once");
    }

    /// iOS's own player, which begins by itself. Someone has pressed Play for that.
    fn add_player(&self, column: &UIStackView, limits: &mut Vec<Retained<NSLayoutConstraint>>) {
        let player = app::track().and_then(|track| Player::open(&track, self.mtm()));
        let Some(player) = player else { return };
        let screen = player.screen();
        let Some(view) = screen.view() else { return };
        self.addChildViewController(screen);
        column.addArrangedSubview(&view);
        let height = view.heightAnchor();
        limits.push(match player.shape() {
            Some(shape) => height.constraintEqualToAnchor_multiplier(&view.widthAnchor(), shape),
            None => height.constraintEqualToConstant(SOUND),
        });
        screen.didMoveToParentViewController(Some(self));
        player.begin();
        let _ = self.ivars().player.set(player);
    }

    /// Puts the column into a view that scrolls, above the keyboard.
    fn place(&self, column: &UIView, mut limits: Vec<Retained<NSLayoutConstraint>>) {
        let mtm = self.mtm();
        let root = self.view().expect("viewDidLoad has a view");
        root.setBackgroundColor(Some(&color(|p| p.bg)));
        let scroll = UIScrollView::new(mtm);
        scroll.setKeyboardDismissMode(UIScrollViewKeyboardDismissMode::Interactive);
        for view in [&*scroll as &UIView, column] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
        }
        // SAFETY: UIKit holds the delegate weakly, and this controller owns the view.
        unsafe { scroll.setDelegate(Some(ProtocolObject::from_ref(self))) };
        root.addSubview(&scroll);
        scroll.addSubview(column);
        let safe = root.safeAreaLayoutGuide();
        let keyboard = root.keyboardLayoutGuide();
        let (content, frame) = (scroll.contentLayoutGuide(), scroll.frameLayoutGuide());
        let edge = f64::from(tokens::space(4));
        limits.extend([
            scroll
                .topAnchor()
                .constraintEqualToAnchor(&safe.topAnchor()),
            scroll
                .leadingAnchor()
                .constraintEqualToAnchor(&safe.leadingAnchor()),
            scroll
                .trailingAnchor()
                .constraintEqualToAnchor(&safe.trailingAnchor()),
            scroll
                .bottomAnchor()
                .constraintEqualToAnchor(&keyboard.topAnchor()),
            column
                .topAnchor()
                .constraintEqualToAnchor_constant(&content.topAnchor(), edge),
            column
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&content.bottomAnchor(), -edge),
            // As wide as what is seen, so that it only scrolls up and down.
            column
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&frame.leadingAnchor(), edge),
            column
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&frame.trailingAnchor(), -edge),
        ]);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
    }

    /// Brings everything but the fields up to date. Those belong to whoever types.
    fn fill(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let View {
            shape,
            status,
            busy,
            ..
        } = self.ivars().view.borrow().clone();
        let say = |label: &UILabel, words: Option<&str>| {
            label.setText(words.map(NSString::from_str).as_deref());
            label.setHidden(words.is_none());
        };
        parts.touches.before();
        say(&parts.text, shape.text.as_deref());
        say(&parts.status, status.as_deref());
        let have = parts.buttons.borrow().clone();
        let is_other = !have.iter().map(|(button, _)| button).eq(&shape.buttons);
        if is_other && !parts.touches.holds() {
            for (_, old) in have {
                old.removeFromSuperview();
            }
            let new = shape
                .buttons
                .iter()
                .map(|own| (own.clone(), self.button(own)));
            let new: Vec<_> = new.collect();
            for (_, button) in &new {
                parts.bar.addArrangedSubview(button);
            }
            parts.buttons.replace(new);
        }
        let buttons = parts.buttons.borrow().clone();
        for (own, button) in buttons {
            // Nobody should have to wait for a way out.
            button.setEnabled(!busy || own.action == Action::Back);
        }
    }

    fn button(&self, own: &Button) -> Retained<UIButton> {
        let means = own.action.clone();
        let tap = weakly(self, move |form: &Self| {
            if let Some(means) = touches::tap(Some(means.clone())) {
                form.act(&means);
            }
        });
        button(own, tap, self.mtm())
    }
}

/// Lets someone read the password that they type, and hides it again.
fn reveal(field: &Retained<UITextField>, mtm: MainThreadMarker) -> Retained<UIButton> {
    let field = Weak::from_retained(field);
    let turn = move || {
        if let Some(field) = field.load() {
            let is_hidden = input::is_secret(&field) != Some(false);
            input::set_secret(&field, !is_hidden);
        }
    };
    // Its action stands for the label only. `turn` is what a tap does.
    button(
        &Button::other(Action::Continue, "Show or hide password"),
        turn,
        mtm,
    )
}

/// A button below fields, which does `run`.
pub fn button(own: &Button, run: impl Fn() + 'static, mtm: MainThreadMarker) -> Retained<UIButton> {
    let look = if own.main {
        let look = UIButtonConfiguration::filledButtonConfiguration(mtm);
        look.setBaseBackgroundColor(Some(&color(|p| p.accent)));
        look.setBaseForegroundColor(Some(&color(|p| p.on_accent)));
        look
    } else {
        let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
        let ink: Role = if own.is_danger {
            |p| p.danger
        } else {
            |p| p.accent_text
        };
        look.setBaseForegroundColor(Some(&color(ink)));
        look
    };
    letter(&look);
    // It gives the button its title too.
    let tap = action(&own.label, None, run, mtm);
    let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&tap));
    let height = button.heightAnchor();
    let height = height.constraintGreaterThanOrEqualToConstant(TARGET);
    height.setActive(true);
    button
}
