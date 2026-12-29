//! The page that looks for messages. The index is on this computer, and the server says of
//! each hit whether this person may still see it. All tabs of an account show one search.
use super::lane::{day_name, local};
use crate::{
    body,
    people::{Heard, People},
    workspace::{place_of, route_to},
};
use aulora_account::Account;
use aulora_api::{Id, chat::Message};
use aulora_conversation::{Say, Search};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    App, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Modifiers,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use jiff::tz::TimeZone;

const HINT: &str = "Write what you look for and press Enter. A message has to have all of the \
    words.";
const TOO_MANY: &str = "There are too many matches to go through all of them. Add another word.";

pub struct FindView {
    people: Entity<People>,
    host: Host,
    field: Field,
    /// The phrase that the field and the search both had last.
    known: SharedString,
    /// The account whose search this tab shows.
    opened: Option<u64>,
    zone: TimeZone,
    _follows: [Subscription; 3],
}

/// How many there are, in words. `more` if these aren't all.
fn count(found: usize, more: bool) -> String {
    match (found, more) {
        (0, false) => "No message has all of these words.".into(),
        (1, false) => "1 message".into(),
        // All that were shown are deleted by now.
        (0, true) => "Older messages can have these words.".into(),
        (found, false) => format!("{found} messages"),
        (found, true) => format!("The newest {found} messages"),
    }
}

/// What the search can't find yet.
fn missing((complete, all): (usize, usize)) -> Option<String> {
    (complete < all).then(|| {
        format!(
            "{complete} of {all} conversations can be searched back to their beginning so far. \
             Aulora goes on with the others while it is open."
        )
    })
}

impl FindView {
    pub fn new(people: Entity<People>, host: Host, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("find.field"), "Search messages", cx)
            .placeholder("Words in a message", cx);
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                this.follow(cx);
                this.meet(cx);
            });
        });
        let follows = [
            cx.observe(&people, |this, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.subscribe(&people, |this, _, heard: &Heard, cx| {
                if matches!(heard.say, Say::Found) && this.number(cx) == Some(heard.number) {
                    this.meet(cx);
                    cx.notify();
                }
            }),
            cx.on_release(|this, cx| {
                if let Some(number) = this.opened {
                    this.people
                        .update(cx, |people, cx| people.close_search(number, cx));
                }
            }),
        ];
        Self {
            people,
            host,
            field,
            known: SharedString::default(),
            opened: None,
            zone: TimeZone::system(),
            _follows: follows,
        }
    }

    fn account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        let id = self.host.server(cx)?;
        self.people.read(cx).account(&id)
    }

    fn number(&self, cx: &App) -> Option<u64> {
        self.account(cx).map(|account| account.number)
    }

    /// The window's own field, or another tab, can have asked for something else.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let number = self.number(cx);
        // Someone who signed in again has another account number.
        if number != self.opened {
            let old = std::mem::replace(&mut self.opened, number);
            let model = self.people.clone();
            // The accounts can be what is speaking right now.
            cx.defer(move |cx| {
                model.update(cx, |people, cx| {
                    if let Some(old) = old {
                        people.close_search(old, cx);
                    }
                    if let Some(number) = number {
                        people.open_search(number, cx);
                    }
                });
            });
        }
        let people = self.people.read(cx);
        let Some((phrase, _)) = number.and_then(|number| people.found(number)) else {
            return;
        };
        if *phrase != self.known {
            self.known = phrase.clone();
            let field = self.field.clone();
            field.set_value(self.known.clone(), cx);
        }
    }

    /// Everyone in the results needs a name.
    fn meet(&self, cx: &mut Context<Self>) {
        let Some(number) = self.number(cx) else {
            return;
        };
        let found = self.people.read(cx).found(number);
        let messages = found.into_iter().flat_map(|(_, search)| &search.messages);
        let people = messages.flat_map(|message| {
            let named = message.mentions.users.iter().cloned();
            named.chain([message.author.clone()])
        });
        let people: Vec<Id> = people.collect();
        if !people.is_empty() {
            let model = self.people.clone();
            // The accounts can be what is speaking right now.
            cx.defer(move |cx| model.update(cx, |model, cx| model.meet(number, people, cx)));
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.number(cx) else {
            return;
        };
        let words = self.field.value(cx);
        self.known = words.trim().to_owned().into();
        self.people
            .update(cx, |people, cx| people.look_for(number, &words, cx));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key == "enter"
            && stroke.modifiers == Modifiers::default()
            && !event.is_held
            && self.field.focus_handle(cx).is_focused(w)
            && !self.field.is_composing(cx)
        {
            self.look(cx);
            cx.stop_propagation();
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("find.{name}"))
    }

    fn result(
        &self,
        message: &Message,
        account: &Account,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let colors = self.host.colors(cx);
        let lists = &account.lists;
        let channel = lists.channel(&message.channel);
        let channel = channel.map_or("Conversation".into(), |channel| lists.title(channel));
        let author = if message.author == account.kept.user {
            "You"
        } else {
            lists.called(&message.author)
        };
        let (day, time) = local(message.at, &self.zone);
        let day = day_name(day, local(aulora_account::now().unix, &self.zone).0);
        let part = if message.thread.is_some() {
            ", in a thread"
        } else {
            ""
        };
        let place = format!("{channel}{part}, {day}, {time}");
        let words = body::words(message, Some(lists));
        let id = self.id(&format!("result.{}", message.id));
        let (to, message) = (message.channel.clone(), message.id.clone());
        let host = self.host.clone();
        kit::entry(colors, id, format!("{author}: {words}. {place}"))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(author.to_owned()),
                    )
                    .child(kit::muted(colors, place).min_w_0().truncate()),
            )
            .child(kit::text(words).w_full().line_clamp(3))
            .on_click(move |event: &ClickEvent, w, cx| {
                if let Some(route) = route_to(&to) {
                    let place = place_of(event, cx);
                    host.open_at(&route, message.as_str(), place, w, cx);
                }
            })
    }

    /// What came of the search, in words.
    fn status(&self, search: &Search) -> (String, bool) {
        if let Some(problem) = &search.problem {
            (problem.clone(), true)
        } else if search.is_busy {
            ("Searching…".into(), false)
        } else if search.is_done {
            (count(search.messages.len(), search.has_more()), false)
        } else {
            (HINT.into(), false)
        }
    }
}

impl Focusable for FindView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for FindView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let page = div()
            .id(self.id("page"))
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let Some(account) = self.account(cx) else {
            return page;
        };
        let number = account.number;
        let people = self.people.read(cx);
        let Some((_, search)) = people.found(number) else {
            return page;
        };
        let (status, problem) = self.status(search);
        let results = search.messages.iter();
        let results: Vec<_> = results
            .map(|message| self.result(message, account, cx))
            .collect();
        let more = search.has_more().then(|| {
            let ready = !search.is_busy;
            let label = match search.problem {
                Some(_) => "Try again",
                None => "Show more",
            };
            kit::button(colors, self.id("more"), label, Kind::Other, ready).when(ready, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| {
                    this.people
                        .update(cx, |people, cx| people.more_results(number, cx));
                }))
            })
        });
        let notes = search.cut_short.then(|| TOO_MANY.to_owned());
        let notes = notes.into_iter().chain(missing(people.searched(number)));
        let notes = notes
            .enumerate()
            .map(|(at, note)| kit::note(colors, self.id(&format!("note.{at}")), note));
        let notes: Vec<_> = notes.collect();
        page.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .child(kit::title(self.id("title"), "Search messages"))
                .child(self.field.show_bare(colors, w, cx))
                .child(kit::status(colors, self.id("status"), status, problem))
                .children(notes),
        )
        .child(
            div()
                .id(self.id("results"))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_4()
                .py_2()
                .gap_1()
                .children(results)
                .children(more),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_says_how_much_was_found_and_searched() {
        assert_eq!(count(0, false), "No message has all of these words.");
        assert_eq!(count(1, false), "1 message");
        assert_eq!(count(12, false), "12 messages");
        assert_eq!(count(50, true), "The newest 50 messages");
        assert_eq!(count(0, true), "Older messages can have these words.");
        assert_eq!(missing((3, 3)), None);
        assert_eq!(missing((0, 0)), None);
        assert!(missing((2, 9)).unwrap().starts_with("2 of 9 "));
    }
}
