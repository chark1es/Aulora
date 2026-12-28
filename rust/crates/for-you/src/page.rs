//! For you: what waits for someone in one workspace, and the way to each of it.

use std::{collections::BTreeMap, rc::Rc};

use aulora_client_notices::{Entry, Inbox, Kind, Place as Goal};
use aulora_desktop_people::Model as People;
use aulora_feature::{HostAccount as _, numbered};
use aulora_ui_gpui::{
    features::{Feature, Host, Manifest, Place, Screen},
    kit::{self, Kind as Look},
};
use aulora_workspace::Route;
use gpui::{
    AnyView, App, ClickEvent, Context, Div, Entity, EntityId, FocusHandle, KeyDownEvent, Role,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use jiff::tz::TimeZone;

use crate::{Model, time};

pub(crate) const ID: &str = "for-you";
const NAME: &str = "For you";
const NOTHING: &str = "Nothing waits for you.";
const GONE: &str = "You aren’t signed in here any more.";

pub(crate) struct ForYou(pub Entity<Model>);

impl Feature for ForYou {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: ID,
            name: NAME,
            glyph: "at",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| NAME.into())
    }

    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let model = self.0.clone();
        Rc::new(Page(cx.new(|cx| List::new(model, host, cx))))
    }
}

struct Page(Entity<List>);

impl Screen for Page {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn revision(&self, _: &App) -> u64 {
        0
    }
}

/// Where a place leads on the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Tab(Route, Option<String>),
    /// In the browser.
    Web(String),
}

pub(crate) fn way(place: &Goal) -> Option<Way> {
    let object = |feature: &str, kind: &str, id: &aulora_api::Id| {
        Route::object(feature, kind, id.as_str()).ok()
    };
    let (route, at) = match place {
        Goal::Channel { channel, message } => {
            (object("chat", "channel", channel), message.as_ref())
        }
        // The conversation opens the thread that its message is in.
        Goal::Thread {
            channel,
            thread,
            message,
        } => {
            let message = message.as_ref().unwrap_or(thread);
            (object("chat", "channel", channel), Some(message))
        }
        Goal::Call {
            channel: Some(channel),
            ..
        } => (object("chat", "channel", channel), None),
        Goal::Call { channel: None, .. } => (Route::home("meetings").ok(), None),
        Goal::Meeting { meeting } => (object("meetings", "meeting", meeting), None),
        Goal::Card { card, .. } => (object("board", "card", card), None),
        Goal::Review { repository, number } => {
            // GitHub leads from here to an issue too.
            let page = format!("https://github.com/{repository}/pull/{number}");
            return Some(Way::Web(page));
        }
        Goal::Connections => (Route::home("connections").ok(), None),
        Goal::File { file } => (object("drive", "file", file), None),
        Goal::ForYou => (Route::home(ID).ok(), None),
        Goal::Own { route } => (route.parse().ok(), None),
    };
    Some(Way::Tab(route?, at.map(|at| at.to_string())))
}

struct List {
    view: EntityId,
    model: Entity<Model>,
    host: Host,
    focus: FocusHandle,
    /// The account whose list this tab asked for.
    account: Option<u64>,
    /// Whose pictures these are.
    people: Option<(Entity<People>, Subscription)>,
    /// The keyboard's place for each row, by its entry.
    rows: BTreeMap<String, FocusHandle>,
    _follows: [Subscription; 2],
}

/// A part of the page.
struct Part {
    name: &'static str,
    entries: Vec<Entry>,
}

/// New ones first, then what waits on GitHub, then the rest.
fn parts(inbox: Inbox) -> Vec<Part> {
    let (reviews, rest): (Vec<Entry>, Vec<Entry>) = inbox
        .entries
        .into_iter()
        .partition(|one| one.kind == Kind::Review);
    let (new, earlier) = rest.into_iter().partition(|one| one.new);
    let parts = [("New", new), ("GitHub", reviews), ("Earlier", earlier)];
    let parts = parts.into_iter();
    parts
        .map(|(name, entries)| Part { name, entries })
        .filter(|part| !part.entries.is_empty())
        .collect()
}

impl List {
    fn new(model: Entity<Model>, host: Host, cx: &mut Context<Self>) -> Self {
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.settle(cx));
        });
        let closing = model.clone();
        Self {
            _follows: [
                cx.observe(&model, |this, _, cx| {
                    this.settle(cx);
                    this.look(cx);
                    cx.notify();
                }),
                cx.on_release(move |this, cx| {
                    this.look_away(cx);
                    if let Some(account) = this.account {
                        closing.update(cx, |model, cx| model.list(account, false, cx));
                    }
                }),
            ],
            view: cx.entity_id(),
            model,
            host,
            focus: cx.focus_handle().tab_stop(true),
            account: None,
            people: None,
            rows: BTreeMap::new(),
        }
    }

    /// Someone who signed in again has another account.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let access = self.host.account(cx);
        let account = access.as_ref().map(|access| access.number());
        if account == self.account {
            return;
        }
        self.look_away(cx);
        self.people = access.map(|access| {
            let people = People::of(&access, cx);
            let hears = cx.observe(&people, |_, _, cx| cx.notify());
            (people, hears)
        });
        let old = std::mem::replace(&mut self.account, account);
        self.rows.clear();
        // The model may be telling this right now.
        let model = self.model.clone();
        cx.defer(move |cx| {
            model.update(cx, |model, cx| {
                if let Some(old) = old {
                    model.list(old, false, cx);
                }
                if let Some(new) = account {
                    model.list(new, true, cx);
                }
            });
        });
        cx.notify();
    }

    /// Asks for the pictures of everyone in the list.
    fn look(&self, cx: &mut Context<Self>) {
        let (Some(account), Some((people, _))) = (self.account, &self.people) else {
            return;
        };
        let inbox = self.model.read(cx).inbox(account, cx).unwrap_or_default();
        let mut who: Vec<_> = inbox
            .entries
            .into_iter()
            .filter_map(|one| one.who)
            .collect();
        who.sort();
        who.dedup();
        let view = self.view;
        people.update(cx, |people, cx| people.look(view, who, cx));
    }

    fn look_away(&self, cx: &mut App) {
        if let Some((people, _)) = &self.people {
            let view = self.view;
            people.update(cx, |people, cx| people.look_away(view, cx));
        }
    }

    fn go(&self, entry: &Entry, event: &ClickEvent, w: &mut Window, cx: &mut App) {
        // What isn't in the chat is seen once someone has gone there. The chat has marks of
        // its own.
        let chat = matches!(entry.kind, Kind::Message | Kind::Mention | Kind::Thread);
        if let Some(account) = self.account.filter(|_| !chat) {
            self.model
                .update(cx, |model, cx| model.see(account, &entry.id, cx));
        }
        let modifiers = event.modifiers();
        let place = if modifiers.secondary(cx) {
            Place::NewTab
        } else if modifiers.shift {
            Place::OtherPane
        } else {
            Place::Here
        };
        match way(&entry.place) {
            Some(Way::Tab(route, Some(at))) => self.host.open_at(&route, &at, place, w, cx),
            Some(Way::Tab(route, None)) => self.host.open(&route, place, w, cx),
            Some(Way::Web(page)) => self.host.open_external(&page, cx),
            None => {}
        }
    }

    /// Goes through the rows with the arrow keys.
    fn walk(&self, order: &[String], event: &KeyDownEvent, w: &mut Window, cx: &mut App) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let here = order.iter().position(|id| {
            let row = self.rows.get(id);
            row.is_some_and(|row| row.contains_focused(w, cx))
        });
        let last = order.len().saturating_sub(1);
        let next = match event.keystroke.key.as_str() {
            "down" => here.map_or(0, |at| (at + 1).min(last)),
            "up" => here.map_or(last, |at| at.saturating_sub(1)),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        if let Some(row) = order.get(next).and_then(|id| self.rows.get(id)) {
            w.focus(row, cx);
            cx.stop_propagation();
        }
    }

    fn row(&mut self, entry: Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let id = |name: &str| {
            self.host
                .control_id(&format!("for-you.{name}.{}", entry.id))
        };
        let now = self
            .account
            .and_then(|account| Some(numbered(account, cx)?.server_time(cx)));
        let zone = TimeZone::system();
        let time = entry
            .at
            .zip(now)
            .map(|(at, now)| time::words(at, now, &zone));
        let when = entry.when.zip(now);
        let when = when.map(|(at, now)| format!("Starts: {}", time::words(at, now, &zone)));
        let mut facts: Vec<String> = [time, when].into_iter().flatten().collect();
        if entry.count > 1 && matches!(entry.kind, Kind::Message | Kind::Thread) {
            let what = if entry.kind == Kind::Thread {
                "replies"
            } else {
                "new messages"
            };
            facts.push(format!("{} {what}", entry.count));
        }
        if entry.quiet && entry.kind != Kind::File {
            facts.push("Muted".into());
        }
        let facts = facts.join(" · ");
        let text = entry.text.clone().unwrap_or_default();
        // The word says it, and not only its place on the page.
        let new = if entry.new { "New" } else { "" };
        let spoken: Vec<&str> = [new, &entry.title, &text, &facts]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        let spoken = spoken.join(", ");
        let focus = self.rows.entry(entry.id.clone());
        let focus = focus.or_insert_with(|| cx.focus_handle().tab_stop(true));
        let open = entry.clone();
        // The title has their name, so the picture says nothing by itself.
        let people = self.people.as_ref().map(|(people, _)| people.read(cx));
        let face = people.zip(entry.who.as_ref());
        let face = face.map(|(people, who)| people.face(who, 8));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                kit::text(entry.title.clone())
                    .when(entry.new, |x| x.font_weight(gpui::FontWeight::SEMIBOLD)),
            )
            .when(!text.is_empty(), |x| x.child(kit::text(text.clone())))
            .when(!facts.is_empty(), |x| x.child(kit::muted(colors, facts)));
        let link = kit::entry(colors, id("open"), spoken)
            .track_focus(focus)
            .flex_1()
            .min_w_0()
            .child(div().flex().w_full().gap_3().children(face).child(words))
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                this.go(&open, event, w, cx);
            }));
        let seen = (entry.new && entry.can_be_seen).then(|| {
            let own = entry.id.clone();
            kit::button(colors, id("seen"), "Mark as seen", Look::Quiet, true)
                .aria_label(format!("Mark as seen: {}", entry.title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(account) = this.account {
                        let model = this.model.clone();
                        model.update(cx, |model, cx| model.see(account, &own, cx));
                    }
                }))
        });
        div()
            .id(id("row"))
            .role(Role::ListItem)
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(link)
            .children(seen)
    }

    /// How current the list is, in words.
    fn state(inbox: &Inbox, now: i64) -> Option<String> {
        if let Some(at) = inbox.as_of {
            let at = time::words(at, now, &TimeZone::system());
            return Some(format!("Offline. This is how it was: {at}."));
        }
        if inbox.loading && inbox.entries.is_empty() {
            return Some("Loading…".into());
        }
        inbox.entries.is_empty().then(|| NOTHING.into())
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = |host: &Host, name: &str| host.control_id(&format!("for-you.{name}"));
        let page = kit::page(id(&self.host, "page"), NAME).track_focus(&self.focus);
        let found = self.account.and_then(|account| {
            let inbox = self.model.read(cx).inbox(account, cx)?;
            Some((account, inbox, numbered(account, cx)?.server_time(cx)))
        });
        let Some((account, inbox, now)) = found else {
            return page.child(kit::paragraph(id(&self.host, "gone"), GONE));
        };
        let state = Self::state(&inbox, now);
        let more = inbox.more_threads;
        let any = inbox.entries.iter().any(|one| one.new && one.can_be_seen);
        let (loading, offline) = (inbox.loading_threads, inbox.as_of.is_some());
        let parts = parts(inbox);
        let order: Vec<String> = parts
            .iter()
            .flat_map(|part| part.entries.iter().map(|one| one.id.clone()))
            .collect();
        self.rows.retain(|id, _| order.contains(id));
        let all = kit::button(
            colors,
            id(&self.host, "all"),
            "Mark all as seen",
            Look::Other,
            any,
        )
        .when(!any, |x| x.aria_description("Nothing here is new."))
        .when(any, |x| {
            x.on_click(cx.listener(move |this, _, _, cx| {
                this.model
                    .update(cx, |model, cx| model.see_all(account, cx));
            }))
        });
        let head = div()
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .child(kit::title(id(&self.host, "title"), NAME)),
            )
            .child(all);
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(kit::space(180))
            .gap_2()
            .child(head)
            .children(
                state.map(|words| kit::status(colors, id(&self.host, "state"), words, false)),
            );
        for part in parts {
            let key = part.name.to_lowercase();
            let rows: Vec<_> = part
                .entries
                .into_iter()
                .map(|entry| self.row(entry, cx))
                .collect();
            let name = id(&self.host, &format!("part.{key}"));
            let list = div()
                .id(id(&self.host, &format!("list.{key}")))
                .role(Role::List)
                .aria_label(part.name)
                .flex()
                .flex_col()
                .gap_1()
                .children(rows);
            column = column.child(kit::section(name, part.name)).child(list);
        }
        if more {
            let ready = !loading && !offline;
            let name = if loading {
                "Loading…"
            } else {
                "Load older threads"
            };
            let older = kit::button(colors, id(&self.host, "older"), name, Look::Other, ready)
                .when(offline, |x| x.aria_description("That needs a connection."))
                .when(ready, |x| {
                    x.on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |model, cx| model.older(account, cx));
                    }))
                });
            column = column.child(div().flex().child(older));
        }
        page.on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
            this.walk(&order, event, w, cx);
        }))
        .child(column)
    }
}

#[cfg(test)]
mod tests {
    use aulora_feature::fixtures::id;

    use super::*;

    #[test]
    fn every_place_has_a_way() {
        let tab = |route: &str, at: Option<&str>| {
            let route = route.parse().unwrap();
            Some(Way::Tab(route, at.map(str::to_owned)))
        };
        let message = Goal::Channel {
            channel: id("c"),
            message: Some(id("m1")),
        };
        assert_eq!(way(&message), tab("chat/channel/c", Some("m1")));
        let thread = Goal::Thread {
            channel: id("c"),
            thread: id("m1"),
            message: None,
        };
        assert_eq!(way(&thread), tab("chat/channel/c", Some("m1")));
        let card = Goal::Card {
            board: None,
            card: id("k"),
        };
        assert_eq!(way(&card), tab("board/card/k", None));
        let review = Goal::Review {
            repository: "ridge/maps".into(),
            number: 7,
        };
        let page = "https://github.com/ridge/maps/pull/7";
        assert_eq!(way(&review), Some(Way::Web(page.into())));
        assert_eq!(way(&Goal::ForYou), tab("for-you", None));
        assert_eq!(way(&Goal::Connections), tab("connections", None));
        let own = |route: &str| Goal::Own {
            route: route.into(),
        };
        assert_eq!(way(&own("mail/letter/l1")), tab("mail/letter/l1", None));
        assert_eq!(way(&own("no route")), None);
    }
}
