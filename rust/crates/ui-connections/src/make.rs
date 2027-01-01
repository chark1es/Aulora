//! The form for a card that is made from an issue or pull request.

use aulora_api::Id;
use aulora_connections::{Making, card_draft};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyWindowHandle, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, SharedString,
    Subscription, Window, prelude::*,
};

use crate::{
    model::Model,
    parts::{Look, line, stack},
};

/// The form can go.
pub enum Closed {
    /// The page of its card opens, and gets the keyboard.
    Made,
    /// Nobody wants it any more.
    Left,
}

pub struct MakeCard {
    host: Host,
    model: Entity<Model>,
    url: String,
    title: Field,
    /// Has the keyboard until the title is there.
    focus: FocusHandle,
    /// The name of the draft with the title, for as long as it is another one than GitHub has.
    draft: String,
    /// The draft as the field has it. Nothing until the device has said what it has.
    known: Option<String>,
    /// The title at GitHub as the field has it, while there is no draft.
    usual: String,
    sent: Option<(Id, AnyWindowHandle)>,
    problem: Option<SharedString>,
    _follows: [Subscription; 3],
}

impl EventEmitter<Closed> for MakeCard {}

impl MakeCard {
    /// Call it for a click, while the model isn't speaking.
    pub fn open(
        host: &Host,
        model: Entity<Model>,
        url: String,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_making(accounts, &url, now)
            });
        });
        let this = cx.new(|cx| {
            let look = Look::new(host, "make", cx);
            let title = Field::line(look.id("title"), "Title of the card", cx);
            let follows = [
                title.observe(cx, |this: &mut Self, cx| {
                    this.typed(cx);
                    cx.notify();
                }),
                cx.observe(&model, |this, _, cx| this.follow(cx)),
                cx.on_release(|this, cx| {
                    let url = this.url.clone();
                    this.model.update(cx, |model, cx| {
                        model.drive(cx, |services, accounts, now| {
                            services.close_making(accounts, &url, now)
                        });
                    });
                }),
            ];
            Self {
                host: host.clone(),
                model,
                draft: card_draft(&url),
                url,
                title,
                focus: cx.focus_handle(),
                known: None,
                usual: String::new(),
                sent: None,
                problem: None,
                _follows: follows,
            }
        });
        let form = this.read(cx);
        let first = match form.is_read(cx) {
            true => form.title.focus_handle(cx),
            false => form.focus.clone(),
        };
        w.focus(&first, cx);
        this
    }

    /// Whether the device has said which title somebody wrote here before. Until then nobody can write
    /// another one: there is room for one of them, and the one from before would win.
    fn is_read(&self, cx: &App) -> bool {
        let services = self.model.read(cx).services(cx);
        services.is_some_and(|services| services.draft(&self.draft).is_some())
    }

    fn making<'a>(&self, cx: &'a App) -> Option<&'a Making> {
        self.model.read(cx).services(cx)?.making(&self.url)
    }

    /// Someone typed. The title from GitHub isn't theirs, so nobody keeps it.
    fn typed(&mut self, cx: &mut Context<Self>) {
        if !self.is_read(cx) {
            return;
        }
        let mut text = self.title.value(cx).to_string();
        if text == self.usual {
            text.clear();
        }
        if self.known.as_ref() == Some(&text) || (self.known.is_none() && text.is_empty()) {
            return;
        }
        self.write(text, cx);
    }

    fn write(&mut self, text: String, cx: &mut Context<Self>) {
        self.known = Some(text.clone());
        let name = self.draft.clone();
        self.model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.typed(accounts, &name, text, now)
            });
        });
    }

    /// GitHub has said its title, or the draft is another one: it was read, or written in another
    /// window.
    fn take(&mut self, draft: String, usual: String, cx: &mut Context<Self>) {
        fn shown<'a>(draft: &'a str, usual: &'a str) -> &'a str {
            if draft.is_empty() { usual } else { draft }
        }
        if self.known.as_ref() == Some(&draft) && self.usual == usual {
            return;
        }
        let before = shown(self.known.as_deref().unwrap_or_default(), &self.usual);
        // A letter that was typed right now comes first. It is reported in a moment.
        let is_untouched = *self.title.value(cx) == *before;
        let now = shown(&draft, &usual).to_owned();
        (self.known, self.usual) = (Some(draft), usual);
        if is_untouched {
            self.title.set_value(now, cx);
        }
    }

    /// It is on its way, maybe from another window or from a tab that is closed by now.
    fn is_going(&self, cx: &App) -> bool {
        let services = self.model.read(cx).services(cx);
        self.sent.is_some() || services.is_some_and(|services| services.is_sending(&self.draft))
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        // What is on its way comes back if it is refused.
        let has_own = self.known.as_ref().is_some_and(|own| !own.is_empty());
        if has_own && !self.is_going(cx) {
            self.write(String::new(), cx);
            // Or the field gives it to the draft once more.
            self.usual.clear();
            self.title.set_value(String::new(), cx);
        }
        cx.emit(Closed::Left);
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(making) = self.making(cx) else {
            // This person's place in the workspace or their GitHub account is gone.
            cx.emit(Closed::Left);
            return;
        };
        let usual = making.title().unwrap_or(&self.usual).to_owned();
        let services = self.model.read(cx).services(cx);
        let draft = services.and_then(|services| services.draft(&self.draft));
        if let Some(draft) = draft.map(str::to_owned) {
            self.take(draft, usual, cx);
        }
        let Some((op, window)) = self.sent.clone() else {
            return;
        };
        match self.model.update(cx, |model, _| model.ended(&op)) {
            None => {}
            Some(Ok(card)) => {
                self.sent = None;
                let card = card.as_str().and_then(Id::new);
                let route = card.and_then(|id| Route::object("board", "card", id.as_str()).ok());
                let host = self.host.clone();
                cx.defer(move |cx| {
                    if let Some(route) = route {
                        let _ = window.update(cx, |_, w, cx| host.open(&route, Place::Here, w, cx));
                    }
                });
                cx.emit(Closed::Made);
            }
            Some(Err(failure)) => {
                self.sent = None;
                self.problem = Some(failure.message.into());
            }
        }
    }

    fn make(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_going(cx) {
            return;
        }
        self.typed(cx);
        let (url, title) = (self.url.clone(), self.title.value(cx).to_string());
        let op = self.model.update(cx, |model, cx| {
            model.fill_in(cx, |services, accounts, now| {
                services.make_card(accounts, &url, &title, now)
            })
        });
        self.problem = op
            .is_none()
            .then(|| "This device can’t do that right now. Try again.".into());
        self.sent = op.map(|op| (op, w.window_handle()));
        cx.notify();
    }

    fn boards(&self, look: &Look, making: &Making) -> Div {
        let Some(boards) = making.boards() else {
            return stack().child(look.status("wait", "Loading the boards…"));
        };
        if boards.is_empty() {
            let words = "There is no board that you can add a card to.";
            return stack().child(look.text("nothing", words));
        }
        let boards = boards.iter().map(|board| {
            let on = making.board() == Some(&board.id);
            let kind = if on { Kind::Main } else { Kind::Other };
            let words = match board.name.as_str() {
                "" => "Without a name".to_owned(),
                name => name.to_owned(),
            };
            let (model, id) = (self.model.clone(), board.id.clone());
            let url = self.url.clone();
            look.button(&format!("board.{id}"), words, kind, move |_, _, cx| {
                model.update(cx, |model, cx| {
                    model.drive(cx, |services, accounts, now| {
                        services.choose_board(accounts, &url, &id, now)
                    });
                });
            })
            .aria_toggled(on.into())
        });
        let columns = making.columns().iter().map(|column| {
            let on = making.column() == Some(column.id.as_str());
            let kind = if on { Kind::Main } else { Kind::Other };
            let (model, id) = (self.model.clone(), column.id.clone());
            let url = self.url.clone();
            let name = format!("column.{id}");
            look.button(&name, column.name.clone(), kind, move |_, _, cx| {
                model.update(cx, |model, cx| {
                    model.drive(cx, |services, accounts, now| {
                        services.choose_column(accounts, &url, &id, now)
                    });
                });
            })
            .aria_toggled(on.into())
        });
        stack()
            .child(look.note("boards", "Board"))
            .child(line().children(boards.collect::<Vec<_>>()))
            .child(look.note("columns", "Column"))
            .child(line().children(columns.collect::<Vec<_>>()))
    }
}

impl Render for MakeCard {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::new(&self.host, "make", cx);
        let is_read = self.is_read(cx);
        if is_read && self.focus.is_focused(w) {
            // It was waiting there for this.
            let title = self.title.focus_handle(cx);
            w.focus(&title, cx);
        }
        let Some(making) = self.making(cx) else {
            return stack();
        };
        let services = self.model.read(cx).services(cx);
        let online = services.is_some_and(|all| all.is_online());
        let unknown = services.and_then(|all| look.unknown(&self.model, all, &self.draft));
        let going = self.is_going(cx);
        let question = making.question();
        let ready = question.is_some()
            && making.column().is_some()
            && !self.title.value(cx).trim().is_empty()
            && unknown.is_none()
            && is_read
            && !going;
        let title = self.title.value(cx).to_string();
        let problem = self.problem.clone();
        let problem = problem.or_else(|| Some(making.problem()?.message.clone().into()));
        let words = "Make the card";
        let make = if ready {
            let make = cx.listener(|this: &mut Self, _, w, cx| this.make(w, cx));
            look.button("yes", words, Kind::Main, make)
        } else {
            look.waiting("yes", words)
        };
        let close = cx.listener(|this: &mut Self, _, _, cx| this.cancel(cx));
        let waits = if online {
            "Looking what others will see…"
        } else {
            "You’re offline. Try again once you’re connected."
        };
        // Without an answer, the problem says why.
        let sees = question.or_else(|| making.problem().is_none().then(|| waits.into()));
        stack()
            .gap_4()
            .child(kit::section(look.id("section"), "Make a card"))
            .child(self.boards(&look, making))
            // Nobody changes it on its way, because the card has what was sent.
            .child(match (unknown, going) {
                (Some(unknown), _) => unknown,
                (None, true) => stack().child(look.text("title.sent", title)),
                (None, false) if is_read => stack().child(self.title.show(look.colors, w, cx)),
                (None, false) => {
                    let words = "Looking for the title you wrote before…";
                    stack().child(look.status("title.wait", words).track_focus(&self.focus))
                }
            })
            .children(problem.map(|words| look.problem("problem", words)))
            .children(sees.map(|words| look.status("question", words)))
            .child(
                line()
                    .child(make)
                    .child(look.button("no", "Cancel", Kind::Other, close)),
            )
    }
}
