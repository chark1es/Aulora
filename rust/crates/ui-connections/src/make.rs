//! The form for a card that is made from an issue or pull request.

use aulora_api::Id;
use aulora_connections::Making;
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyWindowHandle, App, Context, Div, Entity, EventEmitter, Focusable, SharedString,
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
    /// The title of the issue is in the field, or somebody wrote another one.
    has_title: bool,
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
                    this.has_title |= !this.title.value(cx).is_empty();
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
                url,
                title,
                has_title: false,
                sent: None,
                problem: None,
                _follows: follows,
            }
        });
        w.focus(&this.read(cx).title.focus_handle(cx), cx);
        this
    }

    fn making<'a>(&self, cx: &'a App) -> Option<&'a Making> {
        self.model.read(cx).services(cx)?.making(&self.url)
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(making) = self.making(cx) else {
            // This person's place in the workspace or their GitHub account is gone.
            cx.emit(Closed::Left);
            return;
        };
        if let Some(title) = making.title().map(str::to_owned)
            && !self.has_title
        {
            self.has_title = true;
            self.title.set_value(title, cx);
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
        if self.sent.is_some() {
            return;
        }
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
        let Some(making) = self.making(cx) else {
            return stack();
        };
        let online = (self.model.read(cx).services(cx)).is_some_and(|all| all.is_online());
        let question = making.question();
        let ready = question.is_some()
            && making.column().is_some()
            && !self.title.value(cx).trim().is_empty()
            && self.sent.is_none();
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
        let close = cx.listener(|_: &mut Self, _, _, cx| cx.emit(Closed::Left));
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
            .child(match &self.sent {
                None => stack().child(self.title.show(look.colors, w, cx)),
                Some(_) => stack().child(look.text("title.sent", title)),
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
