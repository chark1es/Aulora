//! The page about someone: who they are, whether they are there, and a note that nobody else can
//! read.

use aulora_api::{
    Id,
    people::{GetProfile, Profile},
};
use aulora_people::{Choosing, Noted, Say};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, EntityId, FocusHandle, Focusable, Render, SharedString,
    Subscription, Task, Window, div, prelude::*,
};

use crate::{
    chat,
    model::Model,
    parts::{NOBODY, OfAccount, is_attached, line},
};

const TITLE: &str = "Profile";
const NOTE: &str = "Only you can read this note.";

pub struct PersonView {
    host: Host,
    /// This view, for whoever counts whom it shows.
    view: EntityId,
    user: Id,
    model: Option<Entity<Model>>,
    /// What only their page shows, such as what they say about themselves.
    profile: Option<Profile>,
    problem: Option<SharedString>,
    note: Field,
    /// What the field and the shared note both had last.
    known: SharedString,
    /// This tab wants to go to the conversation with them.
    waits: bool,
    goes: Option<Id>,
    focus: FocusHandle,
    asks: Option<Task<()>>,
    _typed: Subscription,
    _follows: Vec<Subscription>,
}

impl OfAccount for PersonView {
    fn host(&self) -> &Host {
        &self.host
    }

    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }

    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self.leave(cx);
        self._follows = vec![
            cx.observe(&model, |this, _, cx| this.follow(cx)),
            cx.subscribe(&model, |this, _, say: &Say, cx| {
                match say {
                    Say::Open(channel) if this.waits => this.goes = Some(channel.clone()),
                    Say::Tell(_) => {}
                    Say::Open(_) | Say::Saved(_) | Say::Lost(_) => return,
                }
                this.waits = false;
                cx.notify();
            }),
        ];
        let (user, view) = (self.user.clone(), self.view);
        model.update(cx, |model, cx| {
            model.look(view, vec![user.clone()], cx);
            model.drive(cx, |people, accounts, now| {
                people.open_note(accounts, &user, now)
            });
        });
        self.model = Some(model);
        self.ask(cx);
        self.follow(cx);
    }
}

impl PersonView {
    pub fn new(host: Host, user: Id, cx: &mut Context<Self>) -> Self {
        let note = Field::editor(host.control_id("person.note"), "Private note", cx);
        note.set_rows(5, cx);
        cx.on_release(|this, cx| this.leave(cx)).detach();
        Self {
            _typed: note.observe(cx, |this: &mut Self, cx| this.typed(cx)),
            host,
            view: cx.entity_id(),
            user,
            model: None,
            profile: None,
            problem: None,
            note,
            known: SharedString::default(),
            waits: false,
            goes: None,
            focus: cx.focus_handle().tab_stop(true),
            asks: None,
            _follows: vec![],
        }
    }

    fn leave(&mut self, cx: &mut App) {
        self._follows.clear();
        (self.asks, self.profile) = (None, None);
        let view = self.view;
        if let Some(model) = self.model.take() {
            let user = self.user.clone();
            model.update(cx, |model, cx| {
                model.look_away(view, cx);
                model.change(cx, |people| people.close_note(&user));
            });
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("person.{name}"))
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        let access = model.read(cx).access.clone();
        let user = self.user.clone();
        let answer = access.ask(&GetProfile { user }, cx);
        self.asks = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(profile) => {
                        if let Some(model) = &this.model {
                            let person = profile.person.clone();
                            model.update(cx, |model, cx| {
                                model.change(cx, |people| people.meet(person));
                            });
                        }
                        (this.profile, this.problem) = (Some(profile), None);
                    }
                    Err(failure) => this.problem = Some(failure.message.into()),
                }
                cx.notify();
            });
        }));
    }

    fn noted(&self, cx: &App) -> Option<Noted> {
        let people = self.model.as_ref()?.read(cx).people()?;
        Some(people.note(&self.user))
    }

    /// The note is shared with other tabs, and comes from the server or the store at first.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(noted) = self.noted(cx) else { return };
        if noted.text != *self.known {
            self.known = noted.text.into();
            self.note.set_value(self.known.clone(), cx);
        }
    }

    /// The field has changed, or its caret has moved.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.note.value(cx);
        if text == self.known {
            return;
        }
        self.known = text.clone();
        self.change(cx, |people, user| people.write_note(user, text.to_string()));
    }

    fn change(&self, cx: &mut Context<Self>, call: impl FnOnce(&mut aulora_people::People, &Id)) {
        if let Some(model) = &self.model {
            let user = &self.user;
            model.update(cx, |model, cx| {
                model.change(cx, |people| call(people, user));
            });
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        let user = &self.user;
        model.update(cx, |model, cx| {
            model.drive(cx, |people, accounts, now| {
                people.save_note(accounts, user, now)
            });
        });
    }

    fn talk(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone().filter(|_| !self.waits) else {
            return;
        };
        self.waits = true;
        let mut who = Choosing::default();
        who.toggle(self.user.clone());
        model.update(cx, |model, cx| {
            model.drive(cx, |people, accounts, now| {
                people.talk_to(accounts, &who, now)
            });
        });
        cx.notify();
    }

    fn note(&self, noted: &Noted, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let ready = noted.changed && !noted.saving;
        let button = |name: &str, words: &'static str, kind| {
            kit::button(colors, self.id(name), words, kind, true)
        };
        let status = if noted.saving {
            Some(("Saving…", false))
        } else if noted.damaged {
            Some((
                "The server can’t open this note any more. A new one takes its place.",
                true,
            ))
        } else if noted.loading {
            Some(("Loading…", false))
        } else if noted.changed {
            Some(("Not saved yet. This computer keeps it until then.", false))
        } else {
            None
        };
        let status = status.map(|(words, bad)| kit::status(colors, self.id("noted"), words, bad));
        let problem = noted.problem.clone();
        let problem = problem.map(|words| kit::status(colors, self.id("refused"), words, true));
        let meanwhile =
            noted.meanwhile.clone().map(|theirs| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(kit::note(
                        colors,
                        self.id("theirs.about"),
                        "You saved this on another device meanwhile:",
                    ))
                    .child(kit::paragraph(self.id("theirs"), theirs))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("take", "Take that one", Kind::Other).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.change(cx, aulora_people::People::undo_note);
                                }),
                            ))
                            .child(button("insist", "Keep mine", Kind::Other).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.change(cx, aulora_people::People::insist_note);
                                }),
                            )),
                    )
            });
        let save = kit::button(colors, self.id("save"), "Save note", Kind::Other, ready)
            .when(ready, |x| {
                x.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .child(kit::note(colors, self.id("note.about"), NOTE))
            .child(self.note.show(colors, w, cx))
            .children(meanwhile)
            .children(problem)
            .children(status)
            .child(div().flex().child(save))
    }

    fn page(&self, model: &Model, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let (people, account) = (model.people()?, model.access.workspace(cx)?);
        let colors = self.host.colors(cx);
        let person = people.person(&self.user);
        let Some(person) = person.filter(|person| person.member.is_some()) else {
            let (words, bad) = match (&self.problem, &self.profile) {
                (Some(problem), _) => (problem.clone(), true),
                (None, Some(_)) => ("This person isn’t in the workspace any more.".into(), false),
                (None, None) => ("Loading…".into(), false),
            };
            return Some(kit::status(colors, self.id("status"), words, bad).into_any_element());
        };
        let line = line(model, account, person, colors);
        let real = person.name.clone().filter(|name| **name != *line.name);
        let real = real.map(|name| kit::note(colors, self.id("account"), name));
        let bio = self.profile.as_ref().and_then(|it| it.bio.clone());
        let bio = bio.filter(|bio| !bio.trim().is_empty());
        let bio = bio.map(|bio| kit::paragraph(self.id("bio"), bio));
        let ready = !self.waits;
        let talk = Choosing::offers(person, &account.kept.user).then(|| {
            let words = if ready { "Message" } else { "Opening…" };
            kit::button(colors, self.id("talk"), words, Kind::Main, ready)
                .aria_label(format!("Message {}", line.name))
                .when(ready, |x| {
                    x.on_click(cx.listener(|this, _, _, cx| this.talk(cx)))
                })
        });
        let title = kit::title(self.id("title"), line.name);
        let title = title.when_some(line.color, |x, color| x.text_color(color));
        let noted = people.note(&self.user);
        // A note says by itself why it couldn't be saved.
        let notice = model.notice().filter(|_| noted.problem.is_none());
        let notice = notice.map(|words| kit::status(colors, self.id("problem"), words, true));
        let is_me = self.user == account.kept.user;
        let column = kit::column()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(model.face(&self.user, 16))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(title)
                            .children(real)
                            .child(kit::note(colors, self.id("about"), line.about)),
                    ),
            )
            .children(bio)
            .children(notice)
            .children(talk.map(|talk| div().flex().child(talk)))
            .when(!is_me, |x| x.child(self.note(&noted, w, cx)));
        Some(column.into_any_element())
    }
}

impl Focusable for PersonView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PersonView {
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
        kit::page(self.id("page"), TITLE)
            .track_focus(&self.focus)
            .child(shown.unwrap_or_else(nobody))
    }
}
