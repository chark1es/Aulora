//! A new conversation: whom it is with, found by name. The tab goes there once it is open.

use aulora_api::Id;
use aulora_people::{Choosing, Of, Say, Step};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, EntityId, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, Render, Role, SharedString, Stateful, Subscription, Window, div, prelude::*,
};

use crate::{
    chat,
    model::Model,
    parts::{Line, NOBODY, OfAccount, hold_focus, is_attached, line},
};

pub const TITLE: &str = "New conversation";
const ABOUT: &str = "Choose one person, or several for a group. If you already have a \
    conversation with them, it opens.";

pub struct BeginView {
    host: Host,
    /// This view, for whoever counts whom it shows.
    view: EntityId,
    model: Option<Entity<Model>>,
    who: Choosing,
    field: Field,
    /// This tab started one, and goes there.
    waits: bool,
    /// The next frame goes there.
    goes: Option<Id>,
    _typed: Subscription,
    _follows: Vec<Subscription>,
}

impl OfAccount for BeginView {
    fn host(&self) -> &Host {
        &self.host
    }

    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }

    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self.leave(cx);
        self.who = Choosing::default();
        self._follows = vec![
            cx.observe(&model, |this, _, cx| this.follow(cx)),
            cx.subscribe(&model, |this, _, say: &Say, cx| {
                match say {
                    Say::Open(channel) if this.waits => this.goes = Some(channel.clone()),
                    Say::Open(_) | Say::Saved(_) => return,
                    // Why it didn't work stands on the page.
                    Say::Tell(_) | Say::Lost(_) => {}
                }
                this.waits = false;
                cx.notify();
            }),
        ];
        model.update(cx, |model, cx| {
            model.drive(cx, |people, accounts, now| {
                people.open(accounts, Of::Choice, now)
            });
        });
        self.model = Some(model);
        self.follow(cx);
    }
}

impl BeginView {
    pub fn new(host: Host, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("begin.name"), "Find people by name", cx)
            .placeholder("Name", cx);
        cx.on_release(|this, cx| this.leave(cx)).detach();
        Self {
            _typed: field.observe(cx, |this: &mut Self, cx| this.look(cx)),
            host,
            view: cx.entity_id(),
            model: None,
            who: Choosing::default(),
            field,
            waits: false,
            goes: None,
            _follows: vec![],
        }
    }

    fn leave(&mut self, cx: &mut App) {
        self._follows.clear();
        let view = self.view;
        if let Some(model) = self.model.take() {
            model.update(cx, |model, cx| {
                model.look_away(view, cx);
                model.change(cx, |people| people.close(Of::Choice));
            });
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("begin.{name}"))
    }

    fn drive(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(
            &mut aulora_people::People,
            &mut aulora_account::Accounts,
            aulora_account::Now,
        ) -> Step,
    ) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| model.drive(cx, call));
        }
    }

    /// Whoever has left can't be chosen any more, and everyone here gets a picture.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(model) = self.model.clone() else {
            return;
        };
        let mut seen: Vec<Id> = self.offered(cx).into_iter().map(|line| line.user).collect();
        seen.extend(self.who.chosen().iter().cloned());
        let view = self.view;
        // The model speaks right now.
        cx.defer(move |cx| model.update(cx, |model, cx| model.look(view, seen, cx)));
    }

    /// Someone typed in the field, or moved the caret.
    fn look(&mut self, cx: &mut Context<Self>) {
        let name = self.field.value(cx);
        let people = self
            .model
            .as_ref()
            .and_then(|model| model.read(cx).people());
        if people.is_none_or(|people| people.searched(Of::Choice) == &*name) {
            return;
        }
        self.drive(cx, |people, accounts, now| {
            people.search(accounts, Of::Choice, &name, now)
        });
    }

    fn toggle(&mut self, user: Id, cx: &mut Context<Self>) {
        self.who.toggle(user);
        self.follow(cx);
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.who.problem().is_some() || self.waits {
            return;
        }
        self.waits = true;
        let who = self.who.clone();
        self.drive(cx, |people, accounts, now| {
            people.talk_to(accounts, &who, now)
        });
        cx.notify();
    }

    /// Everyone in the list who can be chosen.
    fn offered(&self, cx: &App) -> Vec<Line> {
        let Some(model) = self.model.as_ref().map(|model| model.read(cx)) else {
            return vec![];
        };
        let account = model.access.workspace(cx);
        let (Some(people), Some(account)) = (model.people(), account) else {
            return vec![];
        };
        let page = self.host.colors(cx);
        let groups = people.listed(Of::Choice).groups.into_iter();
        let all = groups.flat_map(|group| group.people);
        let all = all.filter(|person| Choosing::offers(person, &account.kept.user));
        all.map(|person| line(model, account, person, page))
            .collect()
    }

    /// Enter takes the first one that was found, so that nobody has to leave the field.
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = stroke.modifiers == Modifiers::default() && !event.is_held;
        if !plain
            || stroke.key != "enter"
            || !self.field.focus_handle(cx).is_focused(w)
            || self.field.is_composing(cx)
        {
            return;
        }
        cx.stop_propagation();
        let typed = self.field.value(cx).trim().to_lowercase();
        if typed.is_empty() {
            return self.start(cx);
        }
        // The list can still be that of a shorter name.
        let mut offered = self.offered(cx).into_iter();
        let first = offered.find(|line| line.name.to_lowercase().contains(&typed));
        if let Some(line) = first {
            if !self.who.has(&line.user) {
                self.toggle(line.user, cx);
            }
            self.field.clear(w, cx);
        }
    }

    fn row(&self, line: Line, model: &Model, cx: &Context<Self>) -> Stateful<Div> {
        let on = self.who.has(&line.user);
        let look = kit::Row {
            chosen: on,
            ..kit::Row::default()
        };
        let colors = self.host.colors(cx);
        let id = self.id(&format!("person.{}", line.user));
        let spoken = format!("{}, {}", line.name, line.about);
        let user = line.user.clone();
        kit::row(colors, id, line.name, spoken, look)
            .role(Role::CheckBox)
            .aria_toggled(on.into())
            .h(kit::space(11))
            .child(
                div()
                    .text_size(kit::small())
                    .text_color(kit::color(colors.text_muted))
                    .child(line.about),
            )
            .child(model.face(&line.user, 7))
            .when(on, |x| x.child("✓"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(user.clone(), cx)))
    }

    /// Those who are chosen, also when the list shows others.
    fn chosen(&self, model: &Model) -> Option<String> {
        let people = model.people()?;
        let names = self.who.chosen().iter();
        let names = names.map(|user| people.person(user).map_or("…", aulora_people::name));
        let names: Vec<_> = names.collect();
        (!names.is_empty()).then(|| format!("With {}", names.join(", ")))
    }

    fn page(&self, model: &Model, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let people = model.people()?;
        let colors = self.host.colors(cx);
        let listed = people.listed(Of::Choice);
        let offered = self.offered(cx);
        let status = match (listed.problem, listed.loading, offered.is_empty()) {
            (Some(problem), ..) => Some((problem.to_owned(), true)),
            (None, true, _) => Some(("Loading…".to_owned(), false)),
            (None, false, true) => Some(("Nobody here has that name.".to_owned(), false)),
            (None, false, false) => None,
        };
        let status = status.map(|(words, bad)| kit::status(colors, self.id("status"), words, bad));
        // That nobody is chosen yet, everybody sees.
        let refused = self.who.problem();
        let ready = refused.is_none() && !self.waits;
        let refused = refused.filter(|_| !self.who.chosen().is_empty());
        let refused = refused.map(SharedString::from).or(model.notice());
        let refused = refused.map(|words| kit::status(colors, self.id("refused"), words, true));
        let label = if self.waits {
            "Starting…".to_owned()
        } else {
            self.who.label()
        };
        let start = kit::button(colors, self.id("start"), label, Kind::Main, ready)
            .when(ready, |x| {
                x.on_click(cx.listener(|this, _, _, cx| this.start(cx)))
            });
        let rows = offered.into_iter().map(|line| self.row(line, model, cx));
        let rows: Vec<_> = rows.collect();
        let more = listed.more.then(|| {
            kit::button(colors, self.id("more"), "Show more", Kind::Other, true).on_click(
                cx.listener(|this, _, _, cx| {
                    this.drive(cx, |people, accounts, now| {
                        people.more(accounts, Of::Choice, now)
                    });
                }),
            )
        });
        let chosen = self.chosen(model);
        let chosen = chosen.map(|words| kit::status(colors, self.id("chosen"), words, false));
        let column = kit::column()
            .child(kit::title(self.id("title"), TITLE))
            .child(kit::paragraph(self.id("about"), ABOUT))
            .child(self.field.show(colors, w, cx))
            .children(chosen)
            .children(refused)
            .child(div().flex().child(start))
            .children(status)
            .child(div().flex().flex_col().w_full().children(rows))
            .children(more);
        Some(column.into_any_element())
    }
}

impl Focusable for BeginView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for BeginView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(route) = self.goes.take().and_then(|channel| chat(&channel)) {
            let host = self.host.clone();
            // The shell is drawing now.
            w.defer(cx, move |w, cx| host.open(&route, Place::Here, w, cx));
        }
        let there = is_attached(self, cx);
        let model = self.model.clone().filter(|_| there);
        let shown = model.and_then(|model| self.page(model.read(cx), w, cx));
        let colors = self.host.colors(cx);
        let nobody = || kit::status(colors, self.id("nobody"), NOBODY, false).into_any_element();
        let page = kit::page(self.id("page"), TITLE).on_key_down(cx.listener(Self::key));
        hold_focus(page, shown.is_none(), &self.focus_handle(cx))
            .child(shown.unwrap_or_else(nobody))
    }
}
