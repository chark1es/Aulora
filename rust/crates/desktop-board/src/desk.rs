//! What every view of this feature needs: its tab, the boards, and the parts that several of
//! them draw in the same way.

use aulora_api::{Id, board::Priority};
use aulora_boards::{Boards, Form, FormState, Fresh, Now, Out};
use aulora_client_board::day::{day_of, days_left};
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, KeyDownEvent, Modifiers, Role,
    SharedString, Stateful, Window, div, prelude::*,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::model::Model;

pub(crate) type Colors = &'static Palette;

/// One tab with the boards of its account.
#[derive(Clone)]
pub(crate) struct Desk {
    pub host: Host,
    pub model: Entity<Model>,
}

impl Desk {
    pub fn colors(&self, cx: &App) -> Colors {
        self.host.colors(cx)
    }

    /// The name of a control in this tab.
    pub fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("board.{name}"))
    }

    pub fn boards<'a>(&self, cx: &'a App) -> Option<&'a Boards> {
        self.model.read(cx).boards(cx)
    }

    pub fn now(&self, cx: &App) -> Now {
        self.model.read(cx).now(cx)
    }

    pub fn name(&self, person: &Id, cx: &App) -> SharedString {
        self.model.read(cx).name(person, cx)
    }

    /// Does something with the boards.
    pub fn with(&self, cx: &mut App, call: impl FnOnce(&mut Boards, Now) -> Out) {
        self.model.update(cx, |model, cx| model.with(cx, call));
    }

    pub fn go(&self, kind: &str, id: &Id, event: &ClickEvent, w: &mut Window, cx: &mut App) {
        if let Some(route) = crate::route(kind, id) {
            self.host.open(&route, place_of(event, cx), w, cx);
        }
    }

    pub fn show(&self, route: Option<Route>, w: &mut Window, cx: &mut App) {
        if let Some(route) = route {
            self.host.open(&route, Place::Here, w, cx);
        }
    }

    /// How old what is shown is, in words. Nothing while it is current. With `is_reading` the
    /// computer is still looking whether it has it.
    pub fn age(&self, fresh: &Fresh, is_reading: bool, cx: &App) -> Option<String> {
        let online = self.boards(cx).is_some_and(Boards::is_online);
        match fresh {
            Fresh::Now | Fresh::Gone(_) => None,
            Fresh::Loading if online || is_reading => Some("Loading…".into()),
            Fresh::Loading => {
                Some("This isn’t on this computer yet. It opens once there is a connection.".into())
            }
            Fresh::Old(at) => {
                let at = moment(*at, self.now(cx).server, &TimeZone::system());
                let why = if online { "" } else { "Offline. " };
                Some(format!(
                    "{why}This was true {at}. Newer changes may be missing."
                ))
            }
        }
    }
}

/// Where a click opens something.
pub(crate) fn place_of(event: &ClickEvent, cx: &App) -> Place {
    let modifiers = event.modifiers();
    if modifiers.secondary(cx) {
        Place::NewTab
    } else if modifiers.shift {
        Place::OtherPane
    } else {
        Place::Here
    }
}

// Words.

pub(crate) const PRIORITIES: [Priority; 5] = [
    Priority::None,
    Priority::Low,
    Priority::Medium,
    Priority::High,
    Priority::Urgent,
];

pub(crate) fn priority_name(priority: Priority) -> &'static str {
    match priority {
        Priority::None => "No priority",
        Priority::Low => "Low",
        Priority::Medium => "Medium",
        Priority::High => "High",
        Priority::Urgent => "Urgent",
    }
}

/// A day of a card. It is the same day everywhere.
pub(crate) fn date(at: i64) -> String {
    let day = day_of(at).parse::<Date>();
    day.map_or_else(|_| day_of(at), |day| day.strftime("%-d %b %Y").to_string())
}

/// When a card is due, and whether that is over.
pub(crate) fn due(at: i64, now: i64) -> (String, bool) {
    match days_left(at, now) {
        0 => ("Due today".into(), false),
        1 => ("Due tomorrow".into(), false),
        left => (format!("Due {}", date(at)), left < 0),
    }
}

/// `today at 14:05`, or the day.
pub(crate) fn moment(at: i64, now: i64, zone: &TimeZone) -> String {
    let local = |at: i64| {
        let at = Timestamp::from_millisecond(at).unwrap_or_default();
        at.to_zoned(zone.clone())
    };
    let (at, now) = (local(at), local(now));
    let time = at.strftime("%H:%M");
    if at.date() == now.date() {
        format!("today at {time}")
    } else {
        format!("on {} at {time}", at.strftime("%-d %b %Y"))
    }
}

/// `1 h 20 min`.
pub(crate) fn spent(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// A color of a label. Every color that the server takes is one.
pub(crate) fn label_color(text: &str) -> Option<aulora_tokens::Color> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let color = u32::from_str_radix(digits, 16).ok()?;
    Some(aulora_tokens::Color(color))
}

// Parts.

pub(crate) fn row() -> Div {
    div().flex().items_center()
}

pub(crate) fn col() -> Div {
    div().flex().flex_col()
}

/// Lets screen readers find something that is drawn, such as a label with its color. What
/// stands in a row or a button that says it already doesn't need this.
pub(crate) fn read_as(
    id: SharedString,
    words: impl Into<SharedString>,
    shown: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(words)
        .child(shown)
}

/// A few words that matter less, as wide as they are. Only for eyes, like [`kit::text`].
pub(crate) fn small(colors: Colors, words: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(kit::small())
        .text_color(kit::color(colors.text_muted))
        .child(words.into())
}

/// A few words in a frame, such as a priority. Never only a color. Only for eyes, like
/// [`kit::text`].
pub(crate) fn tag(colors: Colors, words: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .max_w_full()
        .px_1()
        .rounded(kit::space(1))
        .border_1()
        .border_color(kit::color(colors.control))
        .text_size(kit::small())
        .text_color(kit::color(colors.text))
        .truncate()
        .child(words.into())
}

/// The name of a label, with its color beside it. Only for eyes, like [`kit::text`].
pub(crate) fn label(colors: Colors, name: &str, color: &str) -> Div {
    let color = label_color(color).unwrap_or(colors.control);
    row()
        .flex_none()
        .max_w_full()
        .gap_1()
        .text_size(kit::small())
        .text_color(kit::color(colors.text))
        .child(
            div()
                .flex_none()
                .size(kit::space(2))
                .rounded_full()
                .border_1()
                .border_color(kit::color(colors.control))
                .bg(kit::color(color)),
        )
        .child(div().min_w_0().truncate().child(name.to_owned()))
}

/// Something that is on or off, with a word for that and not only a mark.
pub(crate) fn toggle(
    colors: Colors,
    id: SharedString,
    words: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let words = words.into();
    kit::row(
        colors,
        id,
        words.clone(),
        words,
        kit::Row {
            chosen: on,
            ..kit::Row::default()
        },
    )
    .role(Role::CheckBox)
    .aria_toggled(on.into())
    .child(small(colors, if on { "On" } else { "Off" }))
}

/// One of several choices of which one counts.
pub(crate) fn choice(
    colors: Colors,
    id: SharedString,
    words: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    kit::button(colors, id, words, Kind::Other, true)
        .role(Role::RadioButton)
        .aria_toggled(chosen.into())
        .when(chosen, |x| {
            x.bg(kit::color(colors.surface_3))
                .border_color(kit::color(colors.control))
                .font_weight(FontWeight::SEMIBOLD)
        })
}

/// Whether this is Enter alone, and not a key that is held or that an input method needs.
pub(crate) fn enters(event: &KeyDownEvent, field: &Field, w: &Window, cx: &App) -> bool {
    use gpui::Focusable as _;
    let stroke = &event.keystroke;
    stroke.key == "enter"
        && stroke.modifiers == Modifiers::default()
        && !event.is_held
        && field.focus_handle(cx).is_focused(w)
        && !field.is_composing(cx)
}

/// What someone can do about a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Save,
    /// Throws away what was typed.
    Discard,
    /// Saves it in place of what somebody else wrote.
    Replace,
}

/// How a form looks around its field.
pub(crate) struct Around<'a> {
    pub desk: &'a Desk,
    /// Names its controls.
    pub id: String,
    /// What the main button says.
    pub action: &'static str,
    /// What the text is about, for screen readers, such as `description`.
    pub what: &'a str,
    pub form: Option<&'a Form>,
    /// What the server has.
    pub theirs: Option<&'a str>,
    /// Whether there is something to leave, also without a change.
    pub closes: bool,
}

/// A field with how far its text is, and what to do about it.
pub(crate) fn form<V: 'static>(
    around: Around<'_>,
    field: AnyElement,
    act: impl Fn(&mut V, Verb, &mut Window, &mut Context<V>) + Clone + 'static,
    cx: &Context<V>,
) -> Div {
    let Around {
        desk,
        id,
        action,
        what,
        form,
        theirs,
        closes,
    } = around;
    let colors = desk.colors(cx);
    let name = |part: &str| desk.id(&format!("{id}.{part}"));
    let state = form.map(|form| &form.state);
    let words = match state {
        None => None,
        Some(FormState::Writing) => Some(("Not saved yet.".to_owned(), false)),
        Some(FormState::Saving) => Some(("Saving…".to_owned(), false)),
        Some(FormState::Contested) => {
            let words = format!("Someone else changed this {what} meanwhile. Theirs is below.");
            Some((words, true))
        }
        Some(FormState::Earlier) => {
            let words = format!(
                "You wrote another text for this {what} before, and Aulora could only read it now. \
                 It is below."
            );
            Some((words, true))
        }
        Some(FormState::Refused(why)) => Some((why.clone(), true)),
        Some(FormState::Unsure) => {
            let words = "Aulora ended while this was on its way, so it may be there already.";
            Some((words.to_owned(), true))
        }
    };
    let contested = state == Some(&FormState::Contested);
    let ready = !matches!(state, None | Some(FormState::Saving));
    let button = |verb: Verb, words: &'static str, kind: Kind, ready: bool| {
        let part = match verb {
            Verb::Save => "save",
            Verb::Discard => "discard",
            Verb::Replace => "replace",
        };
        let act = act.clone();
        kit::button(colors, name(part), words, kind, ready)
            .aria_label(format!("{words}: {what}"))
            .when(ready, |x| {
                x.on_click(cx.listener(move |this, _, w, cx| act(this, verb, w, cx)))
            })
    };
    let discards = form.is_some() && state != Some(&FormState::Saving);
    // What the person has to choose from: somebody else's text, or an earlier one of their own.
    let is_earlier = state == Some(&FormState::Earlier);
    let earlier = form.filter(|_| is_earlier);
    let earlier = earlier.and_then(|form| Some(form.earlier.first()?.text.as_str()));
    let (mine, other) = if is_earlier {
        ("Save this one", "Take the earlier one")
    } else {
        ("Replace it with mine", "Take theirs")
    };
    let chooses = contested || is_earlier;
    let theirs = earlier.or(theirs.filter(|_| contested)).map(|theirs| {
        kit::paragraph(name("theirs"), theirs.to_owned())
            .p_3()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
    });
    col()
        .w_full()
        .gap_2()
        .child(field)
        .children(words.map(|(words, problem)| kit::status(colors, name("state"), words, problem)))
        .children(theirs)
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .when(chooses, |x| {
                    // None of them stands out: either way, somebody's words go.
                    x.child(button(Verb::Replace, mine, Kind::Other, true))
                        .child(button(Verb::Discard, other, Kind::Other, true))
                })
                .when(!chooses, |x| {
                    x.child(button(Verb::Save, action, Kind::Main, ready))
                        .when(discards, |x| {
                            x.child(button(
                                Verb::Discard,
                                "Discard my changes",
                                Kind::Other,
                                true,
                            ))
                        })
                        .when(closes && form.is_none(), |x| {
                            x.child(button(Verb::Discard, "Close", Kind::Other, true))
                        })
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn dates_and_times_have_words() {
        let day = 1_798_416_000_000;
        assert_eq!(date(day), "28 Dec 2026");
        assert_eq!(due(day, day), ("Due today".into(), false));
        assert_eq!(due(day + DAY, day), ("Due tomorrow".into(), false));
        assert_eq!(due(day, day + DAY), ("Due 28 Dec 2026".into(), true));
        assert_eq!(due(day + 3 * DAY, day), ("Due 31 Dec 2026".into(), false));
        let at = day + 14 * 3_600_000 + 5 * 60_000;
        assert_eq!(moment(at, day, &TimeZone::UTC), "today at 14:05");
        assert_eq!(
            moment(at, day + DAY, &TimeZone::UTC),
            "on 28 Dec 2026 at 14:05"
        );
        for (minutes, words) in [(5, "5 min"), (60, "1 h"), (80, "1 h 20 min")] {
            assert_eq!(spent(minutes), words);
        }
    }

    #[test]
    fn only_a_color_of_six_digits_is_one() {
        assert_eq!(label_color("#15803d"), Some(aulora_tokens::Color(0x15803d)));
        for bad in ["15803d", "#158", "#15803g", ""] {
            assert_eq!(label_color(bad), None, "{bad}");
        }
    }
}
