//! Everybody in the workspace, in the sections of the server, or by a part of their name. Only
//! the rows in view are drawn. Tab leads to one of them, and the arrow keys go on from there.

use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_account::Account;
use aulora_api::{
    Failure, Id,
    access::Readers,
    people::{Section, Status},
};
use aulora_client_chat::here::{Present, groups};
use aulora_people::{Of, name};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
    rows::{ListState, RowKey, list},
};
use gpui::{
    AnyElement, App, Context, Entity, EntityId, FocusHandle, Focusable, KeyDownEvent, Modifiers,
    Render, SharedString, Subscription, Task, Window, div, prelude::*, px,
};

use crate::{
    PEOPLE, begin, channels,
    model::Model,
    parts::{NOBODY, OfAccount, hold_focus, is_attached, line, place_of},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Row {
    /// The name of a section, with how many are in it.
    Head(String),
    /// Someone can stand in two sections for a moment, while they come or go.
    Person(usize, Id),
}

impl Row {
    fn key(&self) -> RowKey {
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        RowKey {
            id: hash.finish(),
            revision: 0,
        }
    }
}

/// For the list beside a conversation that not everybody can read.
struct Within {
    channel: Id,
    /// Who can. Nothing until the server has said so.
    readers: Option<Result<Vec<Id>, Failure>>,
    asks: Option<Task<()>>,
}

pub struct MembersView {
    host: Host,
    /// Beside a conversation, whose head says already what it is.
    is_beside: bool,
    within: Option<Within>,
    /// This view, for whoever counts whom it shows.
    view: EntityId,
    model: Option<Entity<Model>>,
    field: Field,
    rows: Vec<(Row, FocusHandle)>,
    list: ListState,
    /// Whom Tab leads to.
    current: Option<Id>,
    /// How many rows there were when more was asked for.
    asked: Cell<Option<usize>>,
    _typed: Subscription,
    _follows: Option<Subscription>,
}

impl OfAccount for MembersView {
    fn host(&self) -> &Host {
        &self.host
    }

    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }

    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self.leave(cx);
        self._follows = Some(cx.observe(&model, |this, _, cx| this.follow(cx)));
        if self.within.is_some() {
            self.ask_for_readers(&model, cx);
        } else {
            model.update(cx, |model, cx| {
                model.drive(cx, |people, accounts, now| {
                    people.open(accounts, Of::Members, now)
                });
            });
        }
        self.model = Some(model);
        self.follow(cx);
    }
}

fn section(section: &Section, account: &Account) -> String {
    match section {
        Section::All => "Found".to_owned(),
        Section::Role(id) => {
            let mut roles = account.lists.roles().iter();
            let role = roles.find(|role| role.id == *id);
            role.map_or("Online", |role| &role.name).to_owned()
        }
        Section::Online => "Online".to_owned(),
        Section::Offline => "Offline".to_owned(),
    }
}

/// Where two lists begin to differ, and how much is the same at their ends.
fn change<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize) {
    let same = |(one, other): &(&T, &T)| one == other;
    let first = old.iter().zip(new).take_while(same).count();
    let (old, new) = (&old[first..], &new[first..]);
    let last = old.iter().rev().zip(new.iter().rev()).take_while(same);
    (first, last.count())
}

impl MembersView {
    pub fn new(host: Host, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("members.name"), "Find people by name", cx)
            .placeholder("Name", cx);
        cx.on_release(|this, cx| this.leave(cx)).detach();
        Self {
            _typed: field.observe(cx, |this: &mut Self, cx| this.look(cx)),
            host,
            is_beside: false,
            within: None,
            view: cx.entity_id(),
            model: None,
            field,
            rows: vec![],
            list: ListState::new(0, px(400.)),
            current: None,
            asked: Cell::default(),
            _follows: None,
        }
    }

    /// Beside a conversation: everybody, or who can read this channel.
    pub fn beside(host: Host, channel: Option<Id>, cx: &mut Context<Self>) -> Self {
        Self {
            is_beside: true,
            within: channel.map(|channel| Within {
                channel,
                readers: None,
                asks: None,
            }),
            ..Self::new(host, cx)
        }
    }

    fn leave(&mut self, cx: &mut App) {
        self._follows = None;
        let (view, whole) = (self.view, self.within.is_none());
        if let Some(model) = self.model.take() {
            model.update(cx, |model, cx| {
                model.look_away(view, cx);
                if whole {
                    model.change(cx, |people| people.close(Of::Members));
                }
            });
        }
    }

    fn ask_for_readers(&mut self, model: &Entity<Model>, cx: &mut Context<Self>) {
        let Some(within) = &mut self.within else {
            return;
        };
        let channel = within.channel.clone();
        let asked = model.read(cx).access.clone().ask(&Readers { channel }, cx);
        within.asks = Some(cx.spawn(async move |this, cx| {
            let readers = asked.await;
            let _ = this.update(cx, |this, cx| {
                // Their names and whether they are there decide where they stand, so all of
                // them are asked about, and not only those in view.
                if let (Ok(users), Some(model)) = (&readers, &this.model) {
                    let (users, view) = (users.clone(), this.view);
                    model.update(cx, |model, cx| model.look(view, users, cx));
                }
                if let Some(within) = &mut this.within {
                    within.readers = Some(readers);
                }
                this.follow(cx);
            });
        }));
    }

    /// The readers of the channel in the groups that the whole list has, by what somebody
    /// typed.
    fn readers(&self, within: &Within, model: &Model, account: &Account, cx: &App) -> Vec<Row> {
        let (Some(Ok(readers)), Some(people)) = (&within.readers, model.people()) else {
            return vec![];
        };
        let phrase = self.field.value(cx).trim().to_lowercase();
        let known = readers.iter().filter_map(|user| people.person(user));
        let known = known.filter(|person| name(person).to_lowercase().contains(&phrase));
        let present = known.map(|person| {
            let there = people.presence(&person.user);
            let member = person.member.as_ref();
            Present {
                user: person.user.clone(),
                name: name(person).to_owned(),
                there: there.is_some_and(|there| there.status != Status::Offline),
                roles: member
                    .map(|member| member.roles.clone())
                    .unwrap_or_default(),
            }
        });
        let groups = groups(present.collect(), account.lists.roles());
        let rows = groups
            .into_iter()
            .enumerate()
            .flat_map(|(at, (own, users))| {
                let head = format!("{} ({})", section(&own, account), users.len());
                let users = users.into_iter().map(move |user| Row::Person(at, user));
                std::iter::once(Row::Head(head)).chain(users)
            });
        rows.collect()
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("members.{name}"))
    }

    /// Someone typed in the field, or moved the caret.
    fn look(&mut self, cx: &mut Context<Self>) {
        if self.within.is_some() {
            return self.follow(cx);
        }
        let name = self.field.value(cx);
        let Some(model) = &self.model else { return };
        let people = model.read(cx).people();
        if people.is_none_or(|people| people.searched(Of::Members) == &*name) {
            return;
        }
        self.asked.set(None);
        model.update(cx, |model, cx| {
            model.drive(cx, |people, accounts, now| {
                people.search(accounts, Of::Members, &name, now)
            });
        });
    }

    fn listed(&self, cx: &App) -> Vec<Row> {
        let model = self.model.as_ref().map(|model| model.read(cx));
        let Some((model, account)) =
            model.and_then(|model| Some((model, model.access.workspace(cx)?)))
        else {
            return vec![];
        };
        if let Some(within) = &self.within {
            return self.readers(within, model, account, cx);
        }
        let Some(people) = model.people() else {
            return vec![];
        };
        let mut rows = vec![];
        for (at, group) in people.listed(Of::Members).groups.into_iter().enumerate() {
            let title = section(group.section, account);
            rows.push(Row::Head(match group.count {
                Some(count) => format!("{title} ({count})"),
                None => title,
            }));
            let people = group.people.iter();
            rows.extend(people.map(|person| Row::Person(at, person.user.clone())));
        }
        rows
    }

    /// The list is another one, or somebody in it is.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let new = self.listed(cx);
        let old: Vec<Row> = self.rows.iter().map(|(row, _)| row.clone()).collect();
        let (first, last) = change(&old, &new);
        if first == old.len() && old.len() == new.len() {
            return;
        }
        let range = first..old.len() - last;
        let fresh: Vec<_> = new[first..new.len() - last]
            .iter()
            .map(|row| {
                // Whoever has the keyboard keeps it, also in another section.
                let known = self.rows[range.clone()].iter().find(|(own, _)| own == row);
                let focus = known.map(|(_, focus)| focus.clone());
                (row.clone(), focus.unwrap_or_else(|| cx.focus_handle()))
            })
            .collect();
        let keys = fresh.iter();
        let keys = keys.map(|(row, focus)| (row.key(), Some(focus.clone())));
        self.list.splice_rows(range.clone(), keys);
        self.rows.splice(range, fresh);
    }

    /// Up and Down go from one to the next, Home and End to the first and the last one.
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let at = self.rows.iter().position(|(_, focus)| focus.is_focused(w));
        let (Some(at), true) = (at, modifiers == Modifiers::default()) else {
            return;
        };
        let is_person = |at: &usize| matches!(self.rows[*at].0, Row::Person(..));
        let next = match event.keystroke.key.as_str() {
            "up" => (0..at).rev().find(is_person),
            "down" => (at + 1..self.rows.len()).find(is_person),
            "home" => (0..self.rows.len()).find(is_person),
            "end" => (0..self.rows.len()).rev().find(is_person),
            _ => return,
        };
        cx.stop_propagation();
        let Some(next) = next else { return };
        self.list.scroll_to_reveal_item(next);
        let (row, focus) = &self.rows[next];
        if let Row::Person(_, user) = row {
            self.current = Some(user.clone());
        }
        w.focus(&focus.clone(), cx);
        cx.notify();
    }

    /// After a layout: whose pictures are needed, and whether more of the list is.
    fn seen(&self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone().filter(|_| self.within.is_none()) else {
            return;
        };
        let range = self.list.in_view();
        let end = range.end;
        let rows = self.rows.get(range).unwrap_or_default().iter();
        let users = rows.filter_map(|(row, _)| match row {
            Row::Person(_, user) => Some(user.clone()),
            Row::Head(_) => None,
        });
        let (users, view) = (users.collect(), self.view);
        // Once for each length, or it would ask again with every frame.
        let count = self.rows.len();
        let near = end + 20 >= count && self.asked.get() != Some(count);
        let asked = &self.asked;
        model.update(cx, |model, cx| {
            let people = model.people();
            let more = near && people.is_some_and(|people| people.listed(Of::Members).more);
            model.look(view, users, cx);
            if more {
                asked.set(Some(count));
                model.drive(cx, |people, accounts, now| {
                    people.more(accounts, Of::Members, now)
                });
            }
        });
    }

    /// The row that Tab leads to: whom someone was at, or else the first one in view.
    fn stop(&self) -> Option<usize> {
        let view = self.list.in_view();
        let people = self.rows.iter().enumerate();
        let mut people = people.filter_map(|(at, (row, _))| match row {
            Row::Person(_, user) => Some((at, user)),
            Row::Head(_) => None,
        });
        let current = self.current.as_ref();
        let here = people
            .clone()
            .find(|(at, user)| Some(*user) == current && view.contains(at));
        here.or_else(|| people.find(|(at, _)| view.is_empty() || view.contains(at)))
            .map(|(at, _)| at)
    }

    fn row(&self, at: usize, stop: Option<usize>, w: &Window, cx: &Context<Self>) -> AnyElement {
        let nothing = || div().into_any_element();
        let colors = self.host.colors(cx);
        let Some((row, focus)) = self.rows.get(at) else {
            return nothing();
        };
        let user = match row {
            Row::Head(title) => {
                let id = self.id(&format!("head.{at}"));
                let title = kit::section(id, title.clone());
                return div().px_6().pt_4().pb_1().child(title).into_any_element();
            }
            Row::Person(_, user) => user,
        };
        let model = self.model.as_ref().map(|model| model.read(cx));
        let found = model.and_then(|model| {
            let person = model.people()?.person(user)?;
            Some((
                model,
                line(model, model.access.workspace(cx)?, person, colors),
            ))
        });
        let Some((model, line)) = found else {
            return nothing();
        };
        let own = user.clone();
        let focus = focus.clone().tab_stop(stop == Some(at));
        // Its place is in the ID, because someone can stand in two sections for a moment.
        kit::item(
            colors,
            self.id(&format!("person.{at}.{user}")),
            format!("{}, {}", line.name, line.about),
            &focus,
        )
        .flex()
        .items_center()
        .gap_3()
        .w_full()
        .px_6()
        .py_2()
        .cursor_pointer()
        .hover(|x| x.bg(kit::color(colors.surface_2)))
        .when(focus.is_focused(w), |x| x.bg(kit::color(colors.surface_2)))
        .child(model.face(user, 9))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    kit::text(line.name)
                        .truncate()
                        .when_some(line.color, |x, color| x.text_color(color)),
                )
                .child(kit::muted(colors, line.about).truncate()),
        )
        .on_click(cx.listener(move |this, event, w, cx| {
            if let Some(route) = crate::person(&own) {
                this.current = Some(own.clone());
                this.host.open(&route, place_of(event, cx), w, cx);
            }
        }))
        .into_any_element()
    }

    fn page(&self, model: &Model, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let listed = model.people()?.listed(Of::Members);
        let colors = self.host.colors(cx);
        let readers = self.within.as_ref().map(|within| within.readers.as_ref());
        let (problem, loading, old) = match readers {
            None => (listed.problem, listed.loading, listed.old),
            Some(None) => (None, true, false),
            Some(Some(Err(failure))) => (Some(failure.message.as_str()), false, false),
            Some(Some(Ok(_))) => (None, false, !model.access.is_online(cx)),
        };
        let status = match (problem, loading, old) {
            (Some(problem), ..) => Some((problem.to_owned(), true)),
            (None, true, _) => Some(("Loading…".to_owned(), false)),
            (None, false, _) if self.rows.is_empty() => {
                Some(("Nobody here has that name.".to_owned(), false))
            }
            (None, false, true) => Some((
                "Offline. This list may be out of date, and nobody knows who is there.".to_owned(),
                false,
            )),
            (None, false, false) => None,
        };
        let status = status.map(|(words, bad)| {
            let status = kit::status(colors, self.id("status"), words, bad);
            div().px_6().py_2().child(status)
        });
        let go =
            |name: &str, words: &'static str, route: fn() -> Option<aulora_workspace::Route>| {
                kit::button(colors, self.id(name), words, Kind::Other, true).on_click(cx.listener(
                    move |this, event, w, cx| {
                        if let Some(route) = route() {
                            this.host.open(&route, place_of(event, cx), w, cx);
                        }
                    },
                ))
            };
        let (view, stop) = (cx.entity().downgrade(), self.stop());
        let rows = list(self.list.clone(), move |at, w, cx| {
            let row = view.update(cx, |this, cx| this.row(at, stop, w, cx));
            row.unwrap_or_else(|_| div().into_any_element())
        });
        let head = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_3()
            .px_6()
            .py_4()
            .when(!self.is_beside, |x| {
                x.child(kit::title(self.id("title"), PEOPLE)).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(go("begin", begin::TITLE, crate::begin))
                        .child(go("channels", channels::TITLE, crate::channels)),
                )
            })
            .child(self.field.show_bare(colors, w, cx));
        let people = div()
            .id(self.id("list"))
            .flex_1()
            .min_h_0()
            .w_full()
            .on_key_down(cx.listener(Self::key))
            .child(rows.size_full());
        let page = div()
            .flex()
            .flex_col()
            .size_full()
            .child(head)
            .children(status)
            .child(people);
        Some(page.into_any_element())
    }
}

impl Focusable for MembersView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for MembersView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.on_next_frame(w, |this, _, cx| this.seen(cx));
        let there = is_attached(self, cx);
        let model = self.model.clone().filter(|_| there);
        let shown = model.and_then(|model| self.page(model.read(cx), w, cx));
        let colors = self.host.colors(cx);
        let nobody = || {
            let words = kit::status(colors, self.id("nobody"), NOBODY, false);
            div().p_6().child(words).into_any_element()
        };
        let page = div()
            .id(self.id("page"))
            .size_full()
            .bg(kit::color(colors.chat));
        hold_focus(page, shown.is_none(), &self.focus_handle(cx))
            .child(shown.unwrap_or_else(nobody))
    }
}

#[cfg(test)]
mod tests {
    use super::change;

    #[test]
    fn only_what_is_different_is_replaced() {
        for (old, new, same) in [
            ("", "", (0, 0)),
            ("", "ab", (0, 0)),
            ("abc", "abc", (3, 0)),
            ("abc", "axc", (1, 1)),
            ("abc", "abbc", (2, 1)),
            ("aa", "a", (1, 0)),
            ("ab", "ba", (0, 0)),
        ] {
            let (old, new): (Vec<_>, Vec<_>) = (old.chars().collect(), new.chars().collect());
            assert_eq!(change(&old, &new), same, "{old:?} {new:?}");
        }
    }
}
