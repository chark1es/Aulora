//! One message in the list, as a cell. It has every part that a message can have, and hides
//! those that this one doesn't.
use std::cell::{Cell, OnceCell, RefCell};

use aulora_api::Id;
use aulora_screens::chat::{Does, Quote, Reaction, Room, Said, State, Text};
use aulora_screens::files::File;
use aulora_screens::services::Card;
use aulora_screens::text::{Look, Mark};
use aulora_screens::view::{Action, Face, Typed};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{
    Role, code, color, either, font, label, letter, slanted, string, strong,
};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSAttributedStringKey, NSDate, NSDateFormatter, NSDateFormatterStyle,
    NSMutableAttributedString, NSNumber, NSRange, NSString, ns_string,
};
use objc2_ui_kit::{
    NSBackgroundColorAttributeName, NSFontAttributeName, NSForegroundColorAttributeName,
    NSLayoutConstraint, NSLineBreakMode, NSObjectUIAccessibility, NSUnderlineStyle,
    NSUnderlineStyleAttributeName, UIAccessibilityTraitButton, UIButton, UIButtonConfiguration,
    UIButtonConfigurationTitleAlignment, UIControl, UIControlEvents, UIFontTextStyle,
    UIFontTextStyleBody, UIFontTextStyleFootnote, UIFontTextStyleHeadline, UIImageView, UILabel,
    UILayoutConstraintAxis, UIScrollView, UIStackView, UIStackViewAlignment, UITableViewCell,
    UITableViewCellSelectionStyle, UITableViewCellStyle, UITraitCollection, UIView,
};

use crate::app;
use crate::talk::names;
use crate::tile::{Tile, pin};
use crate::touches;

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
const HINT: &str = "Shows what you can do";
/// Between two lines of a message, in points.
const LINES: f64 = 2.;
/// How large the picture beside a name is.
const FACE: f64 = 28.;

struct Parts {
    day: Retained<UILabel>,
    new: Retained<UILabel>,
    /// The picture of whoever wrote it, and their name.
    top: Retained<UIStackView>,
    face: Retained<UIImageView>,
    head: Retained<UILabel>,
    quote: Retained<UIStackView>,
    body: Retained<UILabel>,
    files: Retained<UIStackView>,
    /// Files that a message still waits for.
    going: Retained<UILabel>,
    notes: Retained<UILabel>,
    /// The reactions, in one line that scrolls sideways.
    reactions: Retained<UIScrollView>,
    reactions_row: Retained<UIStackView>,
    replies: Retained<UIStackView>,
    /// What links to GitHub lead to.
    cards: Retained<UIStackView>,
    state: Retained<UILabel>,
    /// Everything above the files. For VoiceOver it is the message, where a player stands below.
    spoken: Retained<Spoken>,
    /// How high that is at least beside a player, also in a message without any words.
    least: Retained<NSLayoutConstraint>,
}

/// The parts that are buttons.
type Taps = (
    Option<Quote>,
    Vec<Reaction>,
    Option<(String, Action)>,
    Vec<Card>,
);

#[derive(Default)]
pub struct MessageIvars {
    parts: OnceCell<Parts>,
    /// The files of the message that it shows, with that message's ID and room.
    tiles: RefCell<Option<Shown>>,
    taps: RefCell<Taps>,
    /// Whose picture it shows, and whether that is still coming.
    face: RefCell<Option<Face>>,
    waits: Cell<bool>,
}

struct Shown {
    room: Room,
    message: Id,
    files: Vec<File>,
    tiles: Vec<Tile>,
}

define_class!(
    // SAFETY: UITableViewCell can be subclassed, and its designated initializer is
    // overridden with a call to super. No Drop.
    #[unsafe(super(UITableViewCell))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraMessage"]
    #[ivars = MessageIvars]
    pub struct Message;

    impl Message {
        /// Light or dark, among others. A generated picture is drawn for one of them.
        #[unsafe(method(traitCollectionDidChange:))]
        fn looks_changed(&self, old: Option<&UITraitCollection>) {
            // SAFETY: matches UITraitEnvironment's declaration, with the argument that came.
            let _: () = unsafe { msg_send![super(self), traitCollectionDidChange: old] };
            self.draw_face();
        }

        /// The table creates its cells itself.
        #[unsafe(method_id(initWithStyle:reuseIdentifier:))]
        fn init_with_style(
            this: Allocated<Self>,
            style: UITableViewCellStyle,
            id: Option<&NSString>,
        ) -> Retained<Self> {
            let this = this.set_ivars(MessageIvars::default());
            // SAFETY: the designated initializer, with the arguments that came.
            let this: Retained<Self> =
                unsafe { msg_send![super(this), initWithStyle: style, reuseIdentifier: id] };
            this.build();
            this
        }
    }
);

define_class!(
    // SAFETY: UIStackView can be subclassed, and nothing of its layout is overridden. No Drop here.
    #[unsafe(super(UIStackView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraSpoken"]
    #[ivars = RefCell<Option<Action>>]
    struct Spoken;

    impl Spoken {
        /// VoiceOver chooses it. A finger goes on to the row, which it is a part of.
        #[unsafe(method(accessibilityActivate))]
        fn chosen(&self) -> bool {
            let choose = self.ivars().borrow().clone();
            if let Some(choose) = &choose {
                app::act(choose, &Typed::default());
            }
            choose.is_some()
        }
    }
);

impl Spoken {
    /// The text of the message has to be in it. iOS 26 finds no element under a finger that only
    /// lies beside or over what is drawn there.
    fn new(parts: &[&UIView], mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: UIView's plain initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setAxis(UILayoutConstraintAxis::Vertical);
        this.setSpacing(LINES);
        for part in parts {
            this.addArrangedSubview(part);
        }
        // SAFETY: a constant on every iOS.
        this.setAccessibilityTraits(unsafe { UIAccessibilityTraitButton }, mtm);
        this.setAccessibilityHint(Some(&string(HINT)), mtm);
        this
    }

    /// Whether it is an element of its own, with these words, or only a part of the row.
    fn says(&self, words: Option<&NSString>, choose: Option<Action>) {
        let mtm = self.mtm();
        self.ivars().replace(choose);
        self.setIsAccessibilityElement(words.is_some(), mtm);
        self.setAccessibilityLabel(words, mtm);
    }
}

/// A moment as this phone writes it, in its language and with its clock.
fn written(at: i64, day: NSDateFormatterStyle, time: NSDateFormatterStyle) -> Retained<NSString> {
    let date = NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.);
    NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(&date, day, time)
}

/// The day and the time, in short.
pub fn when(at: i64) -> String {
    let (day, time) = (
        NSDateFormatterStyle::MediumStyle,
        NSDateFormatterStyle::ShortStyle,
    );
    written(at, day, time).to_string()
}

fn day_of(at: i64) -> String {
    let (day, none) = (
        NSDateFormatterStyle::FullStyle,
        NSDateFormatterStyle::NoStyle,
    );
    written(at, day, none).to_string()
}

/// The day of a message, if the one before is from another.
fn new_day(said: &Said) -> Option<String> {
    let day = day_of(said.at?);
    let is_same = said.before.is_some_and(|before| day_of(before) == day);
    (!is_same).then_some(day)
}

fn put(label: &UILabel, text: Option<&str>) {
    label.setText(text.map(string).as_deref());
    label.setHidden(text.is_none());
}

/// Who wrote it, in the color of their role, and then what they are and when it was.
fn head(said: &Said, time: Option<&str>) -> Retained<NSMutableAttributedString> {
    let name = said.author.as_str();
    let rest = [said.label, time].into_iter().flatten();
    let rest: String = rest.map(|part| format!(" · {part}")).collect();
    let text = NSMutableAttributedString::from_nsstring(&string(&format!("{name}{rest}")));
    let ink = match &said.ink {
        Some(ink) => either(ink.light.as_deref(), ink.dark.as_deref(), |p| p.accent_text),
        None => color(|p| p.accent_text),
    };
    let after = name.encode_utf16().count();
    let all = after + rest.encode_utf16().count();
    // SAFETY: ranges inside the text, and each name comes with the kind of value that it
    // expects.
    unsafe {
        let (whole, own) = (NSRange::new(0, all), NSRange::new(0, after));
        let muted = color(|p| p.text_muted);
        let font = font(UIFontTextStyleHeadline);
        text.addAttribute_value_range(NSFontAttributeName, &font, whole);
        text.addAttribute_value_range(NSForegroundColorAttributeName, &muted, whole);
        text.addAttribute_value_range(NSForegroundColorAttributeName, &ink, own);
    }
    text
}

/// A message as it is drawn. The links in it are rows in the list of what someone can do, so
/// that everyone can reach them.
pub fn rich(
    words: &str,
    marks: &[Mark],
    ink: Role,
    style: &UIFontTextStyle,
) -> Retained<NSMutableAttributedString> {
    let text = NSMutableAttributedString::from_nsstring(&string(words));
    let length = words.encode_utf16().count();
    let put = |name: &NSAttributedStringKey, value: &AnyObject, from: usize, to: usize| {
        // UIKit ends the app over a range that isn't in the text.
        if from < to && to <= length {
            // SAFETY: a range inside the text, and each name below comes with the kind of
            // value that it expects.
            unsafe { text.addAttribute_value_range(name, value, NSRange::new(from, to - from)) };
        }
    };
    // SAFETY: constants on every iOS.
    let (face, inks, back, line) = unsafe {
        (
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSBackgroundColorAttributeName,
            NSUnderlineStyleAttributeName,
        )
    };
    put(face, &font(style), 0, length);
    put(inks, &color(ink), 0, length);
    for Mark { from, to, look } in marks {
        let put = |name: &NSAttributedStringKey, value: &AnyObject| put(name, value, *from, *to);
        // Whether all of it looks like that too. The font of an inner mark replaces an outer one.
        let within = |look: &Look| {
            let mut outer = marks.iter().filter(|outer| outer.look == *look);
            outer.any(|outer| outer.from <= *from && outer.to >= *to)
        };
        match look {
            Look::Bold if within(&Look::Italic) => put(face, &slanted(style, true)),
            Look::Bold => put(face, &strong(style)),
            Look::Italic => put(face, &slanted(style, within(&Look::Bold))),
            Look::Code => {
                put(face, &code(style));
                put(back, &color(|p| p.surface_2));
            }
            Look::Link(_) => {
                put(inks, &color(|p| p.accent_text));
                put(line, &NSNumber::new_isize(NSUnderlineStyle::Single.bits()));
            }
            Look::Name { mine } => {
                put(inks, &color(|p| p.accent_text));
                if *mine {
                    put(back, &color(|p| p.accent_soft));
                }
            }
        }
    }
    text
}

impl Message {
    fn build(&self) {
        let mtm = self.mtm();
        // SAFETY: constants on every iOS.
        let (plain, strong, small) = unsafe {
            (
                UIFontTextStyleBody,
                UIFontTextStyleHeadline,
                UIFontTextStyleFootnote,
            )
        };
        let empty = ns_string!("");
        let (reactions, reactions_row) = names(mtm);
        let (day, new) = (
            label(empty, small, 0, |p| p.text_muted, mtm),
            label(empty, small, 0, |p| p.accent_text, mtm),
        );
        let (top, quote) = (UIStackView::new(mtm), UIStackView::new(mtm));
        let body = label(empty, plain, 0, |p| p.text, mtm);
        let spoken = Spoken::new(&[&day, &new, &top, &quote, &body], mtm);
        let least = spoken.heightAnchor();
        let least = least.constraintGreaterThanOrEqualToConstant(TARGET / 2.);
        let parts = Parts {
            day,
            new,
            top,
            face: UIImageView::new(mtm),
            head: label(empty, strong, 0, |p| p.accent_text, mtm),
            quote,
            body,
            spoken,
            least,
            files: UIStackView::new(mtm),
            going: label(empty, small, 0, |p| p.text_muted, mtm),
            notes: label(empty, small, 0, |p| p.text_muted, mtm),
            reactions,
            reactions_row,
            replies: UIStackView::new(mtm),
            cards: UIStackView::new(mtm),
            state: label(empty, small, 0, |p| p.text_muted, mtm),
        };
        parts.top.setAlignment(UIStackViewAlignment::Center);
        parts.top.setSpacing(f64::from(tokens::space(2)));
        parts.top.addArrangedSubview(&parts.face);
        parts.top.addArrangedSubview(&parts.head);
        for side in [parts.face.widthAnchor(), parts.face.heightAnchor()] {
            side.constraintEqualToConstant(FACE).setActive(true);
        }
        for own in [&parts.quote, &parts.replies, &parts.cards] {
            own.setAxis(UILayoutConstraintAxis::Vertical);
            own.setAlignment(UIStackViewAlignment::Leading);
            own.setHidden(true);
        }
        parts.files.setAxis(UILayoutConstraintAxis::Vertical);
        parts.files.setAlignment(UIStackViewAlignment::Leading);
        parts.files.setSpacing(f64::from(tokens::space(1)));
        parts.files.setHidden(true);
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setSpacing(LINES);
        let rows: [&UIView; 8] = [
            &parts.spoken,
            &parts.files,
            &parts.going,
            &parts.cards,
            &parts.notes,
            &parts.reactions,
            &parts.replies,
            &parts.state,
        ];
        for part in rows {
            column.addArrangedSubview(part);
        }
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        let content = self.contentView();
        content.addSubview(&column);
        let (edge, gap) = (f64::from(tokens::space(4)), 6.);
        // It can give way while the table still guesses the row's height.
        let height = content
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET);
        height.setPriority(999.);
        let limits = [
            column
                .topAnchor()
                .constraintEqualToAnchor_constant(&content.topAnchor(), gap),
            column
                .bottomAnchor()
                .constraintLessThanOrEqualToAnchor_constant(&content.bottomAnchor(), -gap),
            column
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&content.leadingAnchor(), edge),
            column
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&content.trailingAnchor(), -edge),
            height,
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        self.setSelectionStyle(UITableViewCellSelectionStyle::None);
        self.setIsAccessibilityElement(true, mtm);
        // SAFETY: a constant on every iOS.
        self.setAccessibilityTraits(unsafe { UIAccessibilityTraitButton }, mtm);
        self.setAccessibilityHint(Some(&string(HINT)), mtm);
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "a cell is built once");
    }

    /// Pictures that have come since. The rest of the row stays as it is.
    pub fn paint(&self) {
        if self.ivars().waits.get() {
            self.draw_face();
        }
        // Nothing that this calls comes back to the cell.
        if let Some(shown) = &*self.ivars().tiles.borrow() {
            for tile in &shown.tiles {
                tile.paint();
            }
        }
    }

    fn draw_face(&self) {
        let ivars = self.ivars();
        let Some(parts) = ivars.parts.get() else {
            return;
        };
        let face = ivars.face.borrow().clone();
        let found = face.map(|face| app::face(&face, FACE));
        let is_coming = found.as_ref().is_some_and(|(_, is_coming)| *is_coming);
        ivars.waits.set(is_coming);
        parts.face.setHidden(found.is_none());
        let image = found.as_ref().map(|(image, _)| &**image);
        parts.face.setImage(image);
    }

    /// The parts that a finger can tap by themselves. VoiceOver has them in the list of what
    /// someone can do, because the row is one element.
    fn show_taps(&self, parts: &Parts, said: Option<&Said>) {
        let new: Taps = said.map_or_else(Default::default, |said| {
            let reactions = said.reactions.clone();
            let cards = said.cards.clone();
            (said.quote.clone(), reactions, said.replies.clone(), cards)
        });
        if *self.ivars().taps.borrow() == new {
            return;
        }
        let lines = [
            &parts.quote,
            &parts.reactions_row,
            &parts.replies,
            &parts.cards,
        ];
        for line in lines {
            for old in line.arrangedSubviews().to_vec() {
                old.removeFromSuperview();
            }
        }
        let mtm = self.mtm();
        let (quote, reactions, replies, cards) = &new;
        if let Some(quote) = quote {
            // SAFETY: a constant on every iOS.
            let small = unsafe { UIFontTextStyleFootnote };
            let words = string(&format!("{}: {}", quote.author, quote.text));
            let words = label(&words, small, 2, |p| p.text_muted, mtm);
            words.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            let frame = UIControl::new(mtm);
            pin(&words, &frame, 0., mtm);
            // Without anywhere to go, a tap does what it does on the message.
            frame.setUserInteractionEnabled(quote.tap.is_some());
            if let Some(go) = quote.tap.clone() {
                let tap = move || {
                    if let Some(go) = touches::tap(Some(go.clone())) {
                        app::act(&go, &Typed::default());
                    }
                };
                let tap = action("", None, tap, mtm);
                frame.addAction_forControlEvents(&tap, UIControlEvents::TouchUpInside);
            }
            parts.quote.addArrangedSubview(&frame);
        }
        for one in reactions {
            let look = if one.mine {
                UIButtonConfiguration::tintedButtonConfiguration(mtm)
            } else {
                UIButtonConfiguration::grayButtonConfiguration(mtm)
            };
            look.setBaseForegroundColor(Some(&color(|p| p.text)));
            if one.mine {
                look.setBaseBackgroundColor(Some(&color(|p| p.accent)));
            }
            let title = format!("{} {}", one.emoji, one.count);
            let button = self.tap(&title, one.tap.as_ref(), &look);
            parts.reactions_row.addArrangedSubview(&button);
        }
        if let Some((words, open)) = replies {
            let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
            look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
            let button = self.tap(words, Some(open), &look);
            parts.replies.addArrangedSubview(&button);
        }
        for card in cards {
            let look = UIButtonConfiguration::grayButtonConfiguration(mtm);
            look.setBaseForegroundColor(Some(&color(|p| p.text)));
            look.setSubtitle(Some(&string(&card.about)));
            look.setTitleAlignment(UIButtonConfigurationTitleAlignment::Leading);
            let button = self.tap(&card.title, Some(&card.tap), &look);
            parts.cards.addArrangedSubview(&button);
        }
        parts.cards.setHidden(cards.is_empty());
        parts.quote.setHidden(quote.is_none());
        parts.reactions.setHidden(reactions.is_empty());
        parts.replies.setHidden(replies.is_none());
        self.ivars().taps.replace(new);
    }

    fn tap(
        &self,
        title: &str,
        does: Option<&Action>,
        look: &UIButtonConfiguration,
    ) -> Retained<UIButton> {
        letter(look);
        let own = does.cloned();
        let run = move || {
            if let Some(own) = touches::tap(own.clone()) {
                app::act(&own, &Typed::default());
            }
        };
        let run = action(title, None, run, self.mtm());
        let button = UIButton::buttonWithConfiguration_primaryAction(look, Some(&run));
        button.setUserInteractionEnabled(does.is_some());
        button
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);
        button
    }

    fn show_files(&self, parts: &Parts, room: &Room, said: Option<&Said>) {
        let said = said.filter(|said| !said.files.is_empty());
        let is_same = match (&*self.ivars().tiles.borrow(), said) {
            (None, None) => true,
            (Some(old), Some(said)) => {
                old.message == said.message && old.files == said.files && old.room == *room
            }
            _ => false,
        };
        if is_same {
            return self.paint();
        }
        let old = self.ivars().tiles.take();
        for tile in old.iter().flat_map(|old| &old.tiles) {
            tile.frame.removeFromSuperview();
        }
        parts.files.setHidden(said.is_none());
        let Some(said) = said else { return };
        let each = said.files.iter();
        let tiles: Vec<_> = each
            .map(|file| Tile::new(room, &said.message, file, self.mtm()))
            .collect();
        for tile in &tiles {
            parts.files.addArrangedSubview(&tile.frame);
        }
        self.ivars().tiles.replace(Some(Shown {
            room: room.clone(),
            message: said.message.clone(),
            files: said.files.clone(),
            tiles,
        }));
        self.paint();
    }

    /// The row is one element for VoiceOver, unless something in it has controls.
    fn show_spoken(&self, parts: &Parts, room: &Room, said: &Said, words: &NSString) {
        let mtm = self.mtm();
        let tiles = self.ivars().tiles.borrow();
        let players = tiles.iter().flat_map(|shown| &shown.tiles);
        let players: Vec<&UIView> = players.flat_map(Tile::parts).collect();
        let has_players = !players.is_empty();
        self.setIsAccessibilityElement(!has_players, mtm);
        self.setAccessibilityLabel((!has_players).then_some(words), mtm);
        let above: [&UIView; 5] = [
            &parts.day,
            &parts.new,
            &parts.top,
            &parts.quote,
            &parts.body,
        ];
        let is_empty = above.iter().all(|part| part.isHidden());
        parts.spoken.setHidden(is_empty && !has_players);
        parts.least.setActive(has_players);
        if !has_players {
            return parts.spoken.says(None, None);
        }
        let choose = Action::Message(room.clone(), said.message.clone(), Does::Choose);
        parts.spoken.says(Some(words), Some(choose));
        let first: &UIView = &parts.spoken;
        let mut all = vec![first];
        all.extend(players);
        speech::parts_are(self, &all);
    }

    /// Sets everything each time, because the cell may have shown another message.
    pub fn show(&self, room: &Room, said: Option<&Said>) {
        let mtm: MainThreadMarker = self.mtm();
        let parts = self.ivars().parts.get().expect("the initializer built it");
        self.show_files(parts, room, said);
        self.show_taps(parts, said);
        let Some(said) = said else {
            // It is gone, and the table hears of that next.
            parts.top.setHidden(true);
            for part in [&parts.day, &parts.new, &parts.head] {
                put(part, None);
            }
            for part in [&parts.body, &parts.going, &parts.notes, &parts.state] {
                put(part, None);
            }
            parts.spoken.says(None, None);
            self.setIsAccessibilityElement(true, mtm);
            self.setAccessibilityLabel(None, mtm);
            return;
        };
        let day = new_day(said);
        let time = said.at.map(|at| {
            let (none, short) = (
                NSDateFormatterStyle::NoStyle,
                NSDateFormatterStyle::ShortStyle,
            );
            written(at, none, short).to_string()
        });
        put(&parts.day, day.as_deref());
        put(&parts.new, said.fresh.then_some("New"));
        let has_head = !said.joined || said.fresh || day.is_some();
        parts.top.setHidden(!has_head);
        parts.head.setHidden(!has_head);
        let head = head(said, time.as_deref());
        parts.head.setAttributedText(Some(&head));
        self.ivars()
            .face
            .replace(said.face.clone().filter(|_| has_head));
        self.draw_face();
        let notes = (!said.notes.is_empty()).then(|| said.notes.join(" · "));
        put(&parts.notes, notes.as_deref());
        let state = match &said.state {
            State::Here => None,
            State::Sending => Some("Sending…".to_owned()),
            State::Failed(why) => Some(format!("Not sent. {why}")),
        };
        put(&parts.state, state.as_deref());

        let is_text = matches!(said.text, Text::Message(_));
        let ink: Role = if is_text {
            |p| p.text
        } else {
            |p| p.text_muted
        };
        // SAFETY: a constant on every iOS.
        let style = unsafe { UIFontTextStyleBody };
        let body = rich(said.words(), &said.marks, ink, style);
        parts.body.setAttributedText(Some(&body));
        // A message with files can have no words.
        let has_files = !said.files.is_empty() || !said.going.is_empty();
        parts.body.setHidden(has_files && said.words().is_empty());
        let going = said.going.iter().map(|file| file.spoken());
        let going: Vec<_> = going.collect();
        let going = (!going.is_empty()).then(|| going.join("\n"));
        put(&parts.going, going.as_deref());
        let state = if matches!(said.state, State::Failed(_)) {
            color(|p| p.danger)
        } else {
            color(|p| p.text_muted)
        };
        // SAFETY: the property accepts any color.
        unsafe { parts.state.setTextColor(Some(&state)) };
        let back = if said.for_me {
            color(|p| p.accent_soft)
        } else {
            color(|p| p.chat)
        };
        self.setBackgroundColor(Some(&back));
        let spoken = said.spoken(time.as_deref());
        let spoken = day.map_or(spoken.clone(), |day| format!("{day}. {spoken}"));
        self.show_spoken(parts, room, said, &string(&spoken));
    }
}
