//! A new conversation: whom it is with, found by name. `aulora-people` has the people and
//! starts it, and the tab then goes there.
use crate::{
    people::{People, Started},
    workspace::route_to,
};
use aulora_api::Id;
use aulora_people::{Choosing, Of, name, words};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Modifiers, Render, Role,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};

pub const TITLE: &str = "New conversation";
const ABOUT: &str = "Choose one person, or several for a group. If you already have a \
    conversation with them, it opens.";

pub struct BeginView {
    people: Entity<People>,
    host: Host,
    pub number: u64,
    who: Choosing,
    field: Field,
    /// This tab started one, and goes there.
    waits: bool,
    /// The next frame goes there.
    goes: Option<Id>,
    _follows: [Subscription; 4],
}

impl BeginView {
    pub fn new(people: Entity<People>, host: Host, number: u64, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("begin.name"), "Find people by name", cx)
            .placeholder("Name", cx);
        people.update(cx, |people, cx| {
            people.know(number, cx, |known, accounts, now| {
                known.open(accounts, Of::Choice, now)
            });
        });
        let closing = people.clone();
        let follows = [
            cx.observe(&people, |_, _, cx| cx.notify()),
            cx.subscribe(&people, |this, _, started: &Started, cx| {
                if this.waits && started.number == this.number {
                    this.waits = false;
                    this.goes = started.channel.clone();
                    cx.notify();
                }
            }),
            field.observe(cx, |this: &mut Self, cx| this.look(cx)),
            cx.on_release(move |this, cx| {
                closing.update(cx, |people, cx| {
                    people.know(this.number, cx, |known, _, _| {
                        known.close(Of::Choice);
                        aulora_people::Step::default()
                    });
                });
            }),
        ];
        Self {
            people,
            host,
            number,
            who: Choosing::default(),
            field,
            waits: false,
            goes: None,
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("begin.{name}"))
    }

    /// Someone typed in the field, or moved the caret.
    fn look(&mut self, cx: &mut Context<Self>) {
        let name = self.field.value(cx);
        let known = self.people.read(cx).known(self.number);
        if known.is_none_or(|known| known.searched(Of::Choice) == &*name) {
            return;
        }
        let number = self.number;
        self.people.update(cx, |people, cx| {
            people.know(number, cx, |known, accounts, now| {
                known.search(accounts, Of::Choice, &name, now)
            });
        });
    }

    fn toggle(&mut self, user: Id, cx: &mut Context<Self>) {
        let number = self.number;
        // Their name stays here when the list shows others.
        let who = vec![user.clone()];
        self.people
            .update(cx, |people, cx| people.meet(number, who, cx));
        self.who.toggle(user);
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.who.problem().is_some() || self.waits {
            return;
        }
        self.waits = true;
        let (number, who) = (self.number, self.who.clone());
        self.people.update(cx, |people, cx| {
            people.know(number, cx, |known, accounts, now| {
                known.talk_to(accounts, &who, now)
            });
        });
        cx.notify();
    }

    /// Everyone in the list who can be chosen, with what is said about them.
    fn offered(&self, cx: &App) -> Vec<(Id, String, String)> {
        let people = self.people.read(cx);
        let account = people.accounts().account(self.number);
        let (Some(known), Some(account)) = (people.known(self.number), account) else {
            return vec![];
        };
        let now = aulora_account::now();
        let now = account.server_time(now.ticks).unwrap_or(now.unix);
        let listed = known.listed(Of::Choice);
        let all = listed.groups.into_iter().flat_map(|group| group.people);
        let all = all.filter(|person| Choosing::offers(person, &account.kept.user));
        let all = all.map(|person| {
            // Without a connection nobody knows.
            let there = known.presence(&person.user);
            let there = there.map(|there| words::presence(there, now));
            let called = name(person).to_owned();
            (person.user.clone(), called, there.unwrap_or_default())
        });
        all.collect()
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
        if self.field.value(cx).trim().is_empty() {
            return self.start(cx);
        }
        // The list can still be that of a shorter name.
        let typed = self.field.value(cx).trim().to_lowercase();
        let mut offered = self.offered(cx).into_iter();
        let first = offered.find(|(_, called, _)| called.to_lowercase().contains(&typed));
        if let Some((user, ..)) = first {
            if !self.who.has(&user) {
                self.toggle(user, cx);
            }
            self.field.clear(w, cx);
        }
    }

    fn row(
        &self,
        (user, called, there): (Id, String, String),
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let on = self.who.has(&user);
        let look = kit::Row {
            chosen: on,
            ..kit::Row::default()
        };
        let spoken = if there.is_empty() {
            called.clone()
        } else {
            format!("{called}, {there}")
        };
        let colors = self.host.colors(cx);
        let id = self.id(&format!("person.{user}"));
        kit::row(colors, id, called, spoken, look)
            .role(Role::CheckBox)
            .aria_toggled(on.into())
            .child(
                div()
                    .text_size(kit::small())
                    .text_color(kit::color(colors.text_muted))
                    .child(there),
            )
            .when(on, |x| x.child("✓"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(user.clone(), cx)))
    }

    fn chosen(&self, cx: &App) -> Option<String> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        let names = self.who.chosen().iter();
        let names: Vec<_> = names.map(|user| account.lists.called(user)).collect();
        (!names.is_empty()).then(|| format!("With {}", names.join(", ")))
    }
}

impl Focusable for BeginView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for BeginView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(route) = self.goes.take().and_then(|channel| route_to(&channel)) {
            let host = self.host.clone();
            // The shell is drawing now.
            w.defer(cx, move |w, cx| host.open(&route, Place::Here, w, cx));
        }
        let colors = self.host.colors(cx);
        let known = self.people.read(cx).known(self.number);
        let listed = known.map(|known| known.listed(Of::Choice));
        let loading = listed.as_ref().is_none_or(|listed| listed.loading);
        let more = listed.as_ref().is_some_and(|listed| listed.more);
        let problem = listed.as_ref().and_then(|listed| listed.problem);
        let problem = problem.map(str::to_owned);
        let offered = self.offered(cx);
        let status = match (&problem, loading, offered.is_empty()) {
            (Some(problem), ..) => Some((problem.clone(), true)),
            (None, true, _) => Some(("Loading…".to_owned(), false)),
            (None, false, true) => Some(("Nobody here has that name.".to_owned(), false)),
            (None, false, false) => None,
        };
        let status = status.map(|(words, bad)| kit::status(colors, self.id("status"), words, bad));
        // That nobody is chosen yet, everybody sees.
        let refused = self.who.problem();
        let ready = refused.is_none() && !self.waits;
        let refused = refused.filter(|_| !self.who.chosen().is_empty());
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
        let rows: Vec<_> = offered.into_iter().map(|one| self.row(one, cx)).collect();
        let more = more.then(|| {
            kit::button(colors, self.id("more"), "Show more", Kind::Other, true).on_click(
                cx.listener(|this, _, _, cx| {
                    let number = this.number;
                    this.people.update(cx, |people, cx| {
                        people.know(number, cx, |known, accounts, now| {
                            known.more(accounts, Of::Choice, now)
                        });
                    });
                }),
            )
        });
        let chosen = self
            .chosen(cx)
            .map(|words| kit::status(colors, self.id("chosen"), words, false));
        kit::page(self.id("page"), TITLE)
            .on_key_down(cx.listener(Self::key))
            .child(
                kit::column()
                    .child(kit::title(self.id("title"), TITLE))
                    .child(kit::paragraph(self.id("about"), ABOUT))
                    .child(self.field.show(colors, w, cx))
                    .children(chosen)
                    .children(refused)
                    .child(div().flex().child(start))
                    .children(status)
                    .child(div().flex().flex_col().w_full().children(rows))
                    .children(more),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chat::tests::{Stage, id},
        desktop::tests::type_in,
    };
    use aulora_account::fixtures;
    use aulora_api::Server;
    use gpui::TestAppContext;
    use serde_json::json;

    #[gpui::test]
    fn a_group_begins_with_whoever_is_chosen(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.has(vec![], 0, cx);
        stage.tab_to(TITLE, cx);
        stage.press("enter", cx);
        let (theo, ana) = (
            fixtures::person("theo", "Theo Park", None),
            fixtures::person("ana", "Ana Holm", None),
        );
        let mut helper = fixtures::person("bot_b1", "Helper", None);
        helper["member"]["bot"] = true.into();
        let me = fixtures::person("mira", "Mira Lind", None);
        let all = json!({"items": [theo, ana, helper, me], "next": null});
        stage.answer("people.directory", &all, cx);
        assert_eq!(stage.focused(cx), "Find people by name");
        let page = stage.page(cx);
        assert!(page.contains("Theo Park, Online"), "{page}");
        // Neither a bot nor oneself.
        assert!(!page.contains("Helper") && !page.contains("Mira Lind"));

        // Enter takes whoever has that name, also before the server has looked for it.
        type_in(stage.window, "holm", cx);
        stage.press("enter", cx);
        stage.answer("people.by_id", &json!([ana]), cx);
        assert!(stage.page(cx).contains("With Ana Holm"));
        assert_eq!(stage.focused(cx), "Find people by name");
        stage.tab_to("Theo Park, Online", cx);
        stage.press("enter", cx);
        stage.answer("people.by_id", &json!([theo]), cx);
        assert!(stage.page(cx).contains("With Ana Holm, Theo Park"));
        stage.tab_to("Start a group of 3", cx);
        stage.press("enter", cx);
        stage.wait("the group", cx, |this, _| {
            !this.left("access.open_direct").is_empty()
        });
        let asked = stage.left("access.open_direct")[0].clone();
        assert_eq!(asked["args"]["users"], json!(["ana", "theo"]));
        assert_eq!(asked["args"]["group"], true);

        // It is open once the list has it.
        let op = id(asked["op"].as_str().unwrap());
        let output = json!("d9");
        stage.hear(Server::Done { op, output }, cx);
        let opens = |this: &Stage| {
            let mut frames = this.frames.iter();
            frames.any(|frame| frame["type"] == "subscribe" && frame["stream"] == "chat:d9")
        };
        assert!(!opens(&stage));
        let event = Server::Event {
            stream: "user:mira".into(),
            seq: 2,
            kind: "direct".into(),
            data: Some(fixtures::direct("d9", &["mira", "ana", "theo"])),
        };
        stage.hear(event, cx);
        stage.wait("the conversation", cx, |this, cx| {
            // The tab goes there when it is drawn.
            this.page(cx);
            opens(this)
        });
        assert!(!stage.page(cx).contains("Start a group of 3"));
    }
}
