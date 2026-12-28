//! What a tab of this feature shows, and what every one of its pages has: its name, why
//! something didn't work, and words that can't be saved any more.

use std::sync::Arc;

use aulora_api::Id;
use aulora_boards::Say;
use aulora_feature::{Access, HostAccount as _};
use aulora_ui_gpui::{
    features::{Host, Screen},
    kit::{self, Kind},
};
use gpui::{
    AnyView, App, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    SharedString, Subscription, Window, div, prelude::*,
};

use crate::{
    Models,
    board::BoardView,
    card::CardView,
    desk::{Desk, col, row},
    home::HomeView,
    model::{Disk, Model, Said},
    settings::SettingsView,
};

/// What a route leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Home,
    Board(Id),
    Card(Id),
    Settings(Id),
}

enum Inner {
    Home(Entity<HomeView>),
    Board(Entity<BoardView>),
    Card(Entity<CardView>),
    Settings(Entity<SettingsView>),
}

/// The page of one account, as long as someone is signed in to it.
struct Open {
    number: u64,
    desk: Desk,
    inner: Inner,
    _follows: [Subscription; 2],
}

pub(crate) struct Page {
    host: Host,
    target: Target,
    disk: Arc<dyn Disk>,
    models: Models,
    open: Option<Open>,
    /// The title that the tab has.
    named: SharedString,
    problem: Option<SharedString>,
    /// For screen readers.
    spoken: SharedString,
    focus: FocusHandle,
    /// Around everything on the page.
    frame: FocusHandle,
    /// Whether the keyboard was somewhere on the page when it was last anywhere.
    holds: bool,
    _lost: Option<Subscription>,
    _tabs: Option<Subscription>,
}

impl Page {
    pub fn new(
        host: Host,
        target: Target,
        disk: Arc<dyn Disk>,
        models: Models,
        cx: &mut Context<Self>,
    ) -> Self {
        // The shell opens the screen, and can't be asked until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| {
                // It also says when somebody signs in or out.
                this._tabs = this.host.observe(cx, |this: &mut Self, cx| this.settle(cx));
                this.settle(cx);
            });
        });
        Self {
            host,
            target,
            disk,
            models,
            open: None,
            named: SharedString::default(),
            problem: None,
            spoken: SharedString::default(),
            focus: cx.focus_handle().tab_stop(true),
            frame: cx.focus_handle(),
            holds: false,
            _lost: None,
            _tabs: None,
        }
    }

    /// Follows who is signed in. Nothing of one account may stay for another one.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let access = self.host.account(cx);
        let number = access.as_ref().map(Access::number);
        if self.open.as_ref().map(|open| open.number) != number {
            self.open = access.map(|access| self.enter(&access, cx));
            (self.problem, self.spoken) = (None, SharedString::default());
            if self.open.is_none()
                && let Some(server) = self.host.server(cx)
            {
                self.models.borrow_mut().remove(server.as_ref());
            }
            cx.notify();
        }
        self.name_tab(cx);
    }

    fn enter(&mut self, access: &Access, cx: &mut Context<Self>) -> Open {
        let model = Model::of(access, &self.disk, cx);
        if let Some(server) = self.host.server(cx) {
            // One of an earlier sign-in goes with this.
            self.models
                .borrow_mut()
                .insert(server.to_string(), model.clone());
        }
        let desk = Desk {
            host: self.host.clone(),
            model: model.clone(),
        };
        let own = desk.clone();
        let inner = match self.target.clone() {
            Target::Home => Inner::Home(cx.new(|cx| HomeView::new(own, cx))),
            Target::Board(id) => Inner::Board(cx.new(|cx| BoardView::new(own, id, cx))),
            Target::Card(id) => Inner::Card(cx.new(|cx| CardView::new(own, id, cx))),
            Target::Settings(id) => Inner::Settings(cx.new(|cx| SettingsView::new(own, id, cx))),
        };
        Open {
            number: access.number(),
            desk,
            inner,
            _follows: [
                cx.observe(&model, |this, _, cx| {
                    this.settle(cx);
                    cx.notify();
                }),
                cx.subscribe(&model, |this, _, said: &Said, cx| this.hear(&said.0, cx)),
            ],
        }
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        // It is said once, where someone looks.
        if !self.host.is_shown(cx) {
            return;
        }
        match say {
            Say::Tell(why) => self.problem = Some(why.clone().into()),
            Say::Speak(words) => self.spoken = words.clone().into(),
            _ => return,
        }
        cx.notify();
    }

    /// Whatever has the keyboard can go at any time, such as with a board that isn't for this
    /// person any more. Without a new place for it, no key would do anything.
    fn keep_keyboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.focused(cx).is_some() {
            self.holds = self.frame.contains_focused(w, cx);
        }
        if self._lost.is_none() {
            self._lost = Some(cx.on_focus_lost(w, |this, w, cx| {
                if this.holds {
                    w.focus(&this.focus_handle(cx), cx);
                }
            }));
        }
    }

    fn name_tab(&mut self, cx: &mut Context<Self>) {
        let boards = self.open.as_ref().and_then(|open| open.desk.boards(cx));
        let board = |id: &Id| {
            let boards = boards?;
            let open = boards.board(id).and_then(|open| open.board());
            let listed = || boards.listed(id).map(|board| board.name.clone());
            let name = open.map(|board| board.name.clone()).or_else(listed);
            name.filter(|name| !name.is_empty())
        };
        let title: SharedString = match &self.target {
            Target::Home => "Boards".into(),
            // Its name goes with the access to it.
            Target::Board(id) => board(id).unwrap_or_else(|| "Board".into()).into(),
            Target::Settings(id) => match board(id) {
                Some(name) => format!("{name}: settings").into(),
                None => "Board settings".into(),
            },
            Target::Card(id) => {
                let card = boards.and_then(|boards| boards.card(id)?.card());
                let title = card.map(|card| card.summary.title.clone());
                let title = title.filter(|title| !title.is_empty());
                title.unwrap_or_else(|| "Card".into()).into()
            }
        };
        if title != self.named {
            self.named = title.clone();
            let host = self.host.clone();
            // The shell can be what is changing.
            cx.defer(move |cx| host.set_title(title, cx));
        }
    }

    /// Words that nobody received. They are here until someone has copied them or lets go.
    fn rescued(&self, desk: &Desk, cx: &Context<Self>) -> Option<Div> {
        let words = desk.model.read(cx).rescued();
        if words.is_empty() {
            return None;
        }
        let colors = desk.colors(cx);
        let all: Vec<String> = words
            .iter()
            .map(|one| format!("{}:\n{}", one.what, one.text))
            .collect();
        let all = all.join("\n\n");
        let shown = words.iter().enumerate().map(|(at, one)| {
            let id = |part: &str| desk.id(&format!("rescued.{part}.{at}"));
            col()
                .w_full()
                .child(kit::note(colors, id("what"), one.what.clone()))
                .child(kit::paragraph(id("text"), one.text.clone()))
        });
        let shown: Vec<_> = shown.collect();
        let model = desk.model.clone();
        let said = "These words couldn’t be saved, because what they were for is gone. Copy what \
                    you need.";
        Some(
            col()
                .flex_none()
                .gap_2()
                .p_4()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .child(kit::status(colors, desk.id("rescued"), said, true))
                .child(
                    div()
                        .id(desk.id("rescued.words"))
                        .max_h(kit::space(48))
                        .overflow_y_scroll()
                        .children(shown),
                )
                .child(
                    row()
                        .gap_2()
                        .child(
                            kit::button(
                                colors,
                                desk.id("rescued.copy"),
                                "Copy all",
                                Kind::Main,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let words = ClipboardItem::new_string(all.clone());
                                    cx.write_to_clipboard(words);
                                    let host = this.host.clone();
                                    host.announce("Copied", cx);
                                },
                            )),
                        )
                        .child(
                            kit::button(
                                colors,
                                desk.id("rescued.done"),
                                "I don’t need them",
                                Kind::Other,
                                true,
                            )
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| model.forget_rescued(cx));
                            }),
                        ),
                ),
        )
    }
}

impl Focusable for Page {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.open.as_ref().map(|open| &open.inner) {
            Some(Inner::Home(view)) => view.focus_handle(cx),
            Some(Inner::Board(view)) => view.focus_handle(cx),
            Some(Inner::Card(view)) => view.focus_handle(cx),
            Some(Inner::Settings(view)) => view.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_keyboard(w, cx);
        // The tab was chosen before there was anything in it.
        if self.focus.is_focused(w) && self.open.is_some() {
            w.focus(&self.focus_handle(cx), cx);
        }
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("board.{name}"));
        let page = col()
            .size_full()
            .track_focus(&self.frame)
            .bg(kit::color(colors.chat));
        let Some(open) = &self.open else {
            let words = kit::status(colors, id("nobody"), "Nobody is signed in here.", false);
            let nobody = div().size_full().p_6().track_focus(&self.focus);
            return page.child(nobody.child(words));
        };
        let inner: AnyView = match &open.inner {
            Inner::Home(view) => view.clone().into(),
            Inner::Board(view) => view.clone().into(),
            Inner::Card(view) => view.clone().into(),
            Inner::Settings(view) => view.clone().into(),
        };
        let problem = self.problem.clone().map(|words| {
            row()
                .flex_none()
                .gap_2()
                .px_4()
                .py_2()
                .child(kit::status(colors, id("problem"), words, true).flex_1())
                .child(
                    kit::button(colors, id("problem.close"), "Close", Kind::Quiet, true)
                        .aria_label("Close the notice")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.problem = None;
                            cx.notify();
                        })),
                )
        });
        page.children(self.rescued(&open.desk, cx))
            .children(problem)
            .child(div().flex_1().min_h_0().w_full().child(inner))
            .child(kit::spoken(id("spoken"), self.spoken.clone()))
    }
}

pub(crate) struct PageScreen(pub Entity<Page>);

impl Screen for PageScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    /// On a board, the card that someone was at.
    fn anchor(&self, cx: &App) -> Option<String> {
        match &self.0.read(cx).open.as_ref()?.inner {
            Inner::Board(view) => view.read(cx).at().map(ToString::to_string),
            _ => None,
        }
    }

    fn show(&self, anchor: &str, cx: &mut App) {
        let Some(card) = Id::new(anchor) else { return };
        let this = self.0.clone();
        // A page that was just opened has its view after this.
        cx.defer(move |cx| {
            let view = match this.read(cx).open.as_ref().map(|open| &open.inner) {
                Some(Inner::Board(view)) => view.clone(),
                _ => return,
            };
            view.update(cx, |view, cx| view.go_to(card, cx));
        });
    }

    /// Texts are kept on this computer, and what is on its way goes on without the tab.
    fn revision(&self, _: &App) -> u64 {
        0
    }

    fn find(&self, w: &mut Window, cx: &mut App) -> bool {
        let field = match self.0.read(cx).open.as_ref().map(|open| &open.inner) {
            Some(Inner::Board(view)) => view.read(cx).filter_field(),
            Some(Inner::Home(view)) => view.read(cx).search_field(),
            _ => return false,
        };
        w.focus(&field.focus_handle(cx), cx);
        true
    }
}
