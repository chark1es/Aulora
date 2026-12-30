//! The form for an event.

use aulora_api::{
    Id,
    calendar::{Event, Reach, When},
};
use aulora_client_connections::{
    calendar::title,
    day::{Date, Offset, clock, read_clock},
    event::{Form, Times},
    invite,
};
use aulora_connections::Wish;
use aulora_ui_gpui::Field;
use gpui::{App, Context, SharedString, Subscription};
use serde::{Deserialize, Serialize};

use crate::parts::Look;

/// The one draft of an event. Someone writes one at a time.
pub const DRAFT: &str = "event";

const DAY: &str = "Write days like 2027-03-01.";
const TIME: &str = "Write times like 14:30.";

/// Everything that is in the form, as the device keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rough {
    form: Form,
    /// The days and times as they were typed, which may not be any yet.
    typed: [String; 4],
    calendar: Id,
    /// Which event it changes, and the version that the person saw.
    of: Option<(String, String)>,
    /// The version of its series, if it was changed on its own.
    #[serde(default)]
    series_version: Option<String>,
    guests: bool,
    notify: bool,
    /// What the change can be for, if it is one of a series, and what it is for.
    #[serde(default)]
    reaches: Vec<Reach>,
    #[serde(default)]
    reach: Reach,
    /// Names the time that it was then.
    #[serde(default)]
    at: Option<When>,
}

pub struct EventForm {
    pub title: Field,
    pub place: Field,
    pub description: Field,
    /// First day, start, last day and end.
    pub times: [Field; 4],
    rough: Rough,
    /// What the draft and this form both had last.
    pub known: String,
    pub problem: Option<SharedString>,
    _follows: Vec<Subscription>,
}

impl EventForm {
    fn show<T: 'static>(
        look: &Look,
        rough: Rough,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + Clone + 'static,
    ) -> Self {
        let line = |name: &str, label: &'static str, value: &str, cx: &mut Context<T>| {
            let field = Field::line(look.id(&format!("event.{name}")), label, cx);
            field.set_value(value.to_owned(), cx);
            field
        };
        let form = &rough.form;
        let title = line("title", "Title", &form.title, cx);
        let place = line("place", "Place", &form.place, cx);
        let description = Field::text(look.id("event.description"), "Description", 4, cx);
        description.set_value(form.description.clone(), cx);
        let [first, from, last, to] = &rough.typed;
        let times = [
            line("first", "First day", first, cx),
            line("from", "Starts at", from, cx),
            line("last", "Last day", last, cx),
            line("to", "Ends at", to, cx),
        ];
        let fields = [&title, &place, &description].into_iter().chain(&times);
        let follows = fields
            .map(|field| field.observe(cx, changed.clone()))
            .collect();
        Self {
            title,
            place,
            description,
            times,
            rough,
            known: String::new(),
            problem: None,
            _follows: follows,
        }
    }

    pub fn new<T: 'static>(
        look: &Look,
        (first, from): (Date, u16),
        zone: &str,
        calendar: Id,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + Clone + 'static,
    ) -> Self {
        let form = Form::new(first, from, zone);
        let rough = Rough {
            typed: typed(&form),
            form,
            calendar,
            of: None,
            series_version: None,
            guests: false,
            notify: false,
            reaches: vec![],
            reach: Reach::One,
            at: None,
        };
        Self::show(look, rough, cx, changed)
    }

    /// Nothing if its times can't be read.
    pub fn of<T: 'static>(
        look: &Look,
        event: &Event,
        zone: &str,
        offset: Offset,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + Clone + 'static,
    ) -> Option<Self> {
        let form = Form::of(event, zone, offset)?;
        let rough = Rough {
            typed: typed(&form),
            form,
            calendar: event.calendar.clone(),
            of: Some((event.event.clone(), event.version.clone())),
            series_version: event.series_version.clone(),
            guests: invite::has_guests(event),
            // Nobody gets a mail before somebody says so.
            notify: false,
            reaches: event.reaches.clone(),
            reach: Reach::One,
            at: invite::at(event),
        };
        Some(Self::show(look, rough, cx, changed))
    }

    /// From what the device kept. Nothing if there is none.
    pub fn restore<T: 'static>(
        look: &Look,
        text: &str,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + Clone + 'static,
    ) -> Option<Self> {
        let rough = serde_json::from_str(text).ok()?;
        let mut form = Self::show(look, rough, cx, changed);
        text.clone_into(&mut form.known);
        Some(form)
    }

    /// Takes over what somebody changed in another window. A field in which someone types right
    /// now keeps that, and reports it in a moment.
    pub fn follow(&mut self, text: &str, cx: &mut App) {
        text.clone_into(&mut self.known);
        let Ok(new) = serde_json::from_str::<Rough>(text) else {
            return;
        };
        let (before, now) = (&self.rough.form, &new.form);
        let texts = [
            (&self.title, &before.title, &now.title),
            (&self.place, &before.place, &now.place),
            (&self.description, &before.description, &now.description),
        ];
        let times = self.times.iter().zip(&self.rough.typed).zip(&new.typed);
        let times = times.map(|((field, before), now)| (field, before, now));
        take_over(texts.into_iter().chain(times), cx);
        self.rough = new;
    }

    /// Takes over what is in the fields.
    pub fn read(&mut self, cx: &App) {
        self.rough.form.title = self.title.value(cx).to_string();
        self.rough.form.place = self.place.value(cx).to_string();
        self.rough.form.description = self.description.value(cx).to_string();
        self.rough.typed = self
            .times
            .each_ref()
            .map(|field| field.value(cx).to_string());
        if let Ok(times) = self.when() {
            self.rough.form.times = times;
        }
    }

    /// Shows the same moments as the clocks here do by now. See [`Form::keep_up`].
    pub fn keep_up(&mut self, offset: Offset, cx: &mut App) {
        // Half of a time stands for nothing.
        if self.when().is_err() || !self.rough.form.keep_up(offset) {
            return;
        }
        let new = typed(&self.rough.form);
        let before = std::mem::replace(&mut self.rough.typed, new);
        let times = self.times.iter().zip(&before).zip(&self.rough.typed);
        take_over(times.map(|((field, before), now)| (field, before, now)), cx);
    }

    /// Which event it changes, as that was. Nothing for a new one.
    pub fn before(&self, today: Date, offset: Offset) -> Option<String> {
        self.rough.form.before(today, offset)
    }

    /// Whether it changes this very event, and not another time of its series.
    pub fn is_about(&self, event: &Event) -> bool {
        let rough = &self.rough;
        rough
            .of
            .as_ref()
            .is_some_and(|(id, _)| invite::is_one(event, (&rough.calendar, id), rough.at.as_ref()))
    }

    pub fn text(&self) -> String {
        serde_json::to_string(&self.rough).unwrap_or_default()
    }

    /// Whether anything would be lost with it.
    pub fn is_changed(&self, offset: Offset) -> bool {
        self.when().is_err() || self.rough.form.is_changed(offset)
    }

    pub fn is_new(&self) -> bool {
        self.rough.of.is_none()
    }

    pub fn is_whole(&self) -> bool {
        self.rough.form.times.whole
    }

    pub fn calendar(&self) -> &Id {
        &self.rough.calendar
    }

    pub fn set_calendar(&mut self, calendar: Id) {
        self.rough.calendar = calendar;
    }

    /// Whether others are invited, and hear about a change.
    pub fn guests(&self) -> Option<bool> {
        self.rough.guests.then_some(self.rough.notify)
    }

    pub fn set_notify(&mut self, notify: bool) {
        self.rough.notify = notify;
    }

    /// What the change can be for, and what it is for. Empty for a single event.
    pub fn reaches(&self) -> (&[Reach], Reach) {
        (&self.rough.reaches, self.rough.reach)
    }

    pub fn set_reach(&mut self, reach: Reach) {
        self.rough.reach = reach;
    }

    /// Whole days or not. The days and times stay in the fields.
    pub fn set_whole(&mut self, whole: bool, cx: &mut App) {
        self.read(cx);
        self.rough.form.times.take_whole(whole);
        self.rough.typed = typed(&self.rough.form);
        for (field, text) in self.times.iter().zip(&self.rough.typed) {
            field.set_value(text.clone(), cx);
        }
    }

    fn when(&self) -> Result<Times, &'static str> {
        let [first, from, last, to] = &self.rough.typed;
        let mut times = self.rough.form.times.clone();
        times.first = Date::parse(first.trim()).ok_or(DAY)?;
        times.last = Date::parse(last.trim()).ok_or(DAY)?;
        if !times.whole {
            times.from = read_clock(from).ok_or(TIME)?;
            times.to = read_clock(to).ok_or(TIME)?;
        }
        Ok(times)
    }

    /// Whether it is at another time now.
    pub fn moves(&self, offset: Offset) -> bool {
        self.when().is_ok() && self.rough.form.moves(offset)
    }

    /// Whether the clocks skip its start or end.
    pub fn is_shifted(&self, offset: Offset) -> bool {
        self.when().is_ok() && self.rough.form.is_shifted(offset)
    }

    /// What to send, or what is wrong.
    pub fn wish(&mut self, offset: Offset, cx: &App) -> Result<Wish, &'static str> {
        self.read(cx);
        self.when()?;
        let draft = self
            .rough
            .form
            .draft(offset)
            .map_err(|problem| problem.words())?;
        let calendar = self.rough.calendar.clone();
        Ok(match self.rough.of.clone() {
            None => Wish::Create { calendar, draft },
            Some((event, version)) => Wish::Update {
                calendar,
                event,
                version,
                series_version: self.rough.series_version.clone(),
                draft,
                notify: self.rough.notify,
                reach: self.rough.reach,
                at: self.rough.at.clone(),
            },
        })
    }
}

/// Fields with what they had and what they have now.
pub fn take_over<'a>(
    fields: impl Iterator<Item = (&'a Field, &'a String, &'a String)>,
    cx: &mut App,
) {
    for (field, before, now) in fields {
        if before != now && *field.value(cx) == **before {
            field.set_value(now.clone(), cx);
        }
    }
}

fn typed(form: &Form) -> [String; 4] {
    let times = &form.times;
    [
        times.first.to_string(),
        clock(times.from),
        times.last.to_string(),
        clock(times.to),
    ]
}

/// Deletes an event, or these times of its series.
pub fn delete(event: &Event, reach: Reach, notify: bool) -> Wish {
    Wish::Delete {
        calendar: event.calendar.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: event.series_version.clone(),
        title: title(event).to_owned(),
        notify,
        reach,
        at: invite::at(event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_with_half_a_time_is_kept_as_it_is() {
        let form = Form::new(Date::parse("2027-03-01").unwrap(), 600, "Etc/UTC");
        let mut rough = Rough {
            typed: typed(&form),
            form,
            calendar: Id::new("work").unwrap(),
            of: None,
            series_version: None,
            guests: false,
            notify: false,
            reaches: vec![],
            reach: Reach::One,
            at: None,
        };
        assert_eq!(rough.typed, ["2027-03-01", "10:00", "2027-03-01", "11:00"]);
        rough.typed[1] = "9:".into();
        let text = serde_json::to_string(&rough).unwrap();
        assert_eq!(serde_json::from_str::<Rough>(&text).unwrap(), rough);
        // One from before there were series is still good.
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        for new in ["reaches", "reach", "at"] {
            old.as_object_mut().unwrap().remove(new).unwrap();
        }
        assert_eq!(serde_json::from_value::<Rough>(old).unwrap(), rough);
    }

    #[gpui::test]
    fn a_change_in_another_window_leaves_what_is_typed_here(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let field = |name: &'static str, value: &str, cx: &mut App| {
                let field = Field::line(name, name, cx);
                field.set_value(value.to_owned(), cx);
                field
            };
            let title = field("title", "Lunch", cx);
            // Its last letters haven't been reported yet.
            let place = field("place", "Hut at the", cx);
            let from = field("from", "10:00", cx);
            let text = |text: &str| text.to_owned();
            let before = [text("Lunch"), text("Hut"), text("10:00")];
            let now = [text("Long lunch"), text(""), text("10:00")];
            let fields = [&title, &place, &from].into_iter();
            let fields = fields.zip(&before).zip(&now);
            take_over(
                fields.map(|((field, before), now)| (field, before, now)),
                cx,
            );
            let values = [&title, &place, &from].map(|field| field.value(cx).to_string());
            assert_eq!(values, ["Long lunch", "Hut at the", "10:00"]);
        });
    }
}
