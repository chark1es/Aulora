//! One message in the list, as a cell. It has every part that a message can have, and hides
//! those that this one doesn't.
use std::cell::{OnceCell, RefCell};

use aulora_api::Id;
use aulora_screens::chat::{Room, Said, State, Text};
use aulora_screens::files::File;
use aulora_screens::text::{Look, Mark};
use aulora_tokens as tokens;
use aulora_ui_uikit::theme::{Role, code, color, font, label, slanted, string, strong};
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
    NSUnderlineStyleAttributeName, UIAccessibilityTraitButton, UIFontTextStyle,
    UIFontTextStyleBody, UIFontTextStyleFootnote, UIFontTextStyleHeadline, UILabel,
    UILayoutConstraintAxis, UIStackView, UIStackViewAlignment, UITableViewCell,
    UITableViewCellSelectionStyle, UITableViewCellStyle, UIView,
};

use crate::tile::Tile;

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;

struct Parts {
    day: Retained<UILabel>,
    new: Retained<UILabel>,
    head: Retained<UILabel>,
    quote: Retained<UILabel>,
    body: Retained<UILabel>,
    files: Retained<UIStackView>,
    /// Files that a message still waits for.
    going: Retained<UILabel>,
    notes: Retained<UILabel>,
    state: Retained<UILabel>,
}

#[derive(Default)]
pub struct MessageIvars {
    parts: OnceCell<Parts>,
    /// The files of the message that it shows, with that message's ID and room.
    tiles: RefCell<Option<Shown>>,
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
        let parts = Parts {
            day: label(empty, small, 0, |p| p.text_muted, mtm),
            new: label(empty, small, 0, |p| p.accent_text, mtm),
            head: label(empty, strong, 0, |p| p.accent_text, mtm),
            quote: label(empty, small, 2, |p| p.text_muted, mtm),
            body: label(empty, plain, 0, |p| p.text, mtm),
            files: UIStackView::new(mtm),
            going: label(empty, small, 0, |p| p.text_muted, mtm),
            notes: label(empty, small, 0, |p| p.text_muted, mtm),
            state: label(empty, small, 0, |p| p.text_muted, mtm),
        };
        parts
            .quote
            .setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        parts.files.setAxis(UILayoutConstraintAxis::Vertical);
        parts.files.setAlignment(UIStackViewAlignment::Leading);
        parts.files.setSpacing(f64::from(tokens::space(1)));
        parts.files.setHidden(true);
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setSpacing(2.);
        let rows: [&UIView; 9] = [
            &parts.day,
            &parts.new,
            &parts.head,
            &parts.quote,
            &parts.body,
            &parts.files,
            &parts.going,
            &parts.notes,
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
        self.setAccessibilityHint(Some(ns_string!("Shows what you can do")), mtm);
        let is_first = self.ivars().parts.set(parts).is_ok();
        assert!(is_first, "a cell is built once");
    }

    /// Pictures that have come since. The rest of the row stays as it is.
    pub fn paint(&self) {
        // Nothing that this calls comes back to the cell.
        if let Some(shown) = &*self.ivars().tiles.borrow() {
            for tile in &shown.tiles {
                tile.paint();
            }
        }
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

    /// Sets everything each time, because the cell may have shown another message.
    pub fn show(&self, room: &Room, said: Option<&Said>) {
        let mtm: MainThreadMarker = self.mtm();
        let parts = self.ivars().parts.get().expect("the initializer built it");
        self.show_files(parts, room, said);
        let Some(said) = said else {
            // It is gone, and the table hears of that next.
            for part in [&parts.day, &parts.new, &parts.head, &parts.quote] {
                put(part, None);
            }
            for part in [&parts.body, &parts.going, &parts.notes, &parts.state] {
                put(part, None);
            }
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
        let head = match &time {
            Some(time) => format!("{} · {time}", said.author),
            None => said.author.clone(),
        };
        let has_head = !said.joined || said.fresh || day.is_some();
        put(&parts.head, has_head.then_some(head.as_str()));
        let quote = said.quote.as_ref();
        let quote = quote.map(|(author, text)| format!("{author}: {text}"));
        put(&parts.quote, quote.as_deref());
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
        self.setAccessibilityLabel(Some(&string(&spoken)), mtm);
    }
}
