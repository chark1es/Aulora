//! Choosing people: for a card, and for who can see a board. The workspace can have more of
//! them than are known here, so the server looks as well.

use aulora_api::{
    Id,
    people::{Directory, Section},
};
use aulora_ui_gpui::Field;
use gpui::{
    App, AppContext as _, Context, Entity, SharedString, Stateful, Subscription, Task, Window, div,
    prelude::*,
};

use crate::desk::{Desk, col, toggle};
use aulora_ui_gpui::kit;

/// More of them than anyone reads. Typing a name finds the others.
const SHOWN: usize = 40;

pub(crate) struct Picker {
    desk: Desk,
    /// Names its controls.
    part: &'static str,
    field: Field,
    asked: SharedString,
    /// Whom the server found for that, by the name that they have here.
    found: Vec<(Id, SharedString)>,
    _asks: Option<Task<()>>,
    _follows: Subscription,
}

impl Picker {
    pub fn new(desk: &Desk, part: &'static str, cx: &mut App) -> Entity<Self> {
        let desk = desk.clone();
        cx.new(|cx| {
            let field = Field::line(desk.id(&format!("{part}.find")), "Find someone", cx)
                .placeholder("Find someone", cx);
            let follows = field.observe(cx, |this: &mut Self, cx| this.look(cx));
            Self {
                desk,
                part,
                field,
                asked: SharedString::default(),
                found: vec![],
                _asks: None,
                _follows: follows,
            }
        })
    }

    /// Asks for the people with this name.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = SharedString::from(self.field.value(cx).trim().to_owned());
        cx.notify();
        if words == self.asked {
            return;
        }
        self.asked = words.clone();
        self.ask(words, cx);
    }

    /// Someone is about to choose, so whoever is there should be known.
    pub fn begin(&mut self, cx: &mut Context<Self>) {
        self.ask(self.asked.clone(), cx);
    }

    fn ask(&mut self, words: SharedString, cx: &mut Context<Self>) {
        let access = self.desk.model.read(cx).access().clone();
        let question = Directory {
            section: Section::All,
            search: (!words.is_empty()).then(|| words.to_string()),
            after: None,
        };
        let asks = access.ask(&question, cx);
        // One that was asked before doesn't count any more.
        self._asks = Some(cx.spawn(async move |this, cx| {
            let Ok(page) = asks.await else { return };
            let _ = this.update(cx, |this, cx| {
                let found = page.items.into_iter().map(|person| {
                    let nickname = person.member.and_then(|member| member.nickname);
                    let name = nickname.or(person.name).unwrap_or_default();
                    (person.user, SharedString::from(name))
                });
                this.found = found.collect();
                let people = this.found.iter().map(|(id, _)| id.clone()).collect();
                access.meet(people, cx);
                cx.notify();
            });
        }));
    }

    /// Whom someone can choose, by name. `only` if nobody else can be.
    fn people(&self, only: Option<&[Id]>, cx: &App) -> Vec<(Id, SharedString)> {
        let Some(account) = self.desk.model.read(cx).access().workspace(cx) else {
            return vec![];
        };
        let lists = &account.lists;
        let mut all: Vec<(Id, SharedString)> = match only {
            Some(people) => people
                .iter()
                .map(|one| (one.clone(), lists.called(one).to_owned().into()))
                .collect(),
            None => {
                let known = lists.people();
                let known = known.map(|(id, name)| (id.clone(), name.to_owned().into()));
                known.chain(self.found.iter().cloned()).collect()
            }
        };
        let words = self.asked.to_lowercase();
        all.retain(|(_, name)| name.to_lowercase().contains(&words));
        all.sort_by_cached_key(|(id, name)| (name.to_lowercase(), id.clone()));
        all.dedup_by(|a, b| a.0 == b.0);
        all
    }

    /// The field and the people below it, each with whether they are chosen.
    pub fn show<V: 'static>(
        &self,
        only: Option<&[Id]>,
        chosen: &[Id],
        choose: impl Fn(&mut V, Id, bool, &mut Context<V>) + Clone + 'static,
        w: &Window,
        cx: &Context<V>,
    ) -> gpui::Div {
        let colors = self.desk.colors(cx);
        let id = |name: &str| self.desk.id(&format!("{}.{name}", self.part));
        let people = self.people(only, cx);
        let more = people.len().saturating_sub(SHOWN);
        let rows = people.into_iter().take(SHOWN).map(|(person, name)| {
            let on = chosen.contains(&person);
            let choose = choose.clone();
            toggle(colors, id(&person.to_string()), name, on)
                .on_click(cx.listener(move |this, _, _, cx| choose(this, person.clone(), !on, cx)))
        });
        let rows: Vec<Stateful<gpui::Div>> = rows.collect();
        let words = match (rows.is_empty(), more) {
            (true, _) => Some("Nobody has that in their name.".to_owned()),
            (false, 0) => None,
            (false, more) => Some(format!("{more} more. Type a name to find them.")),
        };
        col()
            .w_full()
            .gap_2()
            .child(self.field.show_bare(colors, w, cx))
            .child(
                div()
                    .id(id("list"))
                    .flex()
                    .flex_col()
                    .max_h(kit::space(60))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .children(words.map(|words| kit::status(colors, id("more"), words, false)))
    }
}
