//! Every board that someone may open, a new one, and a search over all of them.

use aulora_api::{
    Id,
    board::{BoardSummary, CardHit, Priority, SearchCards},
};
use aulora_boards::{Boards, Fresh, Say, Search};
use aulora_ui_gpui::{
    Field,
    kit::{self, Kind},
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Stateful, Subscription,
    Window, div, prelude::*,
};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::{
    board::{sentence, title},
    desk::{Desk, col, due, enters, priority_name, row, tag, toggle},
    model::Said,
    people::Picker,
};

/// Tells the searches of all tabs apart.
static VIEWS: AtomicU64 = AtomicU64::new(1);

/// What someone writes for a new board.
struct Making {
    name: Field,
    private: bool,
    members: Vec<Id>,
    /// It was sent, and this is over once it is made.
    sent: bool,
    _follows: Subscription,
}

pub(crate) struct HomeView {
    desk: Desk,
    /// The number of its search.
    view: u64,
    words: Field,
    mine: bool,
    archived: bool,
    /// The archived boards are shown too.
    old: bool,
    making: Option<Making>,
    picker: Entity<Picker>,
    /// The next frame gives the keyboard to the name of the new board.
    begins: bool,
    /// The board that someone just made here.
    made: Option<Id>,
    page: FocusHandle,
    _follows: Vec<Subscription>,
}

/// The boards to show, with only what is archived or only what isn't.
fn shown(boards: &[BoardSummary], old: bool) -> impl Iterator<Item = &BoardSummary> {
    boards.iter().filter(move |board| board.archived == old)
}

/// What came of a search, in words, and whether that is a problem. A page can be empty while
/// there are cards that nobody has looked at.
fn outcome(search: Option<&Search>, online: bool) -> (String, bool) {
    let Some(search) = search else {
        let words = if online {
            "Looks through the titles and descriptions on all boards."
        } else {
            "The search needs a connection."
        };
        return (words.into(), false);
    };
    if let Some(problem) = &search.problem {
        return (problem.clone(), true);
    }
    if search.is_busy {
        return ("Searching…".into(), false);
    }
    let count = search.hits.len();
    let words = match (count, search.has_more()) {
        (0, true) => "Nothing yet. Older cards haven’t been searched.".to_owned(),
        (0, false) => "No card was found.".to_owned(),
        (1, false) => "1 card".to_owned(),
        (count, false) => format!("{count} cards"),
        (_, true) => "Older cards haven’t been searched yet.".to_owned(),
    };
    (words, false)
}

impl HomeView {
    pub fn new(desk: Desk, cx: &mut Context<Self>) -> Self {
        let words = Field::line(desk.id("search"), "Find cards on all boards", cx)
            .placeholder("Words in a title or a description", cx);
        let picker = Picker::new(&desk, "new.people", cx);
        let view = VIEWS.fetch_add(1, Relaxed);
        let closing = desk.model.clone();
        let follows = vec![
            cx.observe(&desk.model, |_, _, cx| cx.notify()),
            cx.observe(&picker, |_, _, cx| cx.notify()),
            words.observe(cx, |_, cx| cx.notify()),
            cx.subscribe(&desk.model, |this: &mut Self, _, said: &Said, cx| {
                if let Say::MadeBoard(board) = &said.0
                    && this.making.as_ref().is_some_and(|making| making.sent)
                {
                    this.making = None;
                    this.made = Some(board.clone());
                    cx.notify();
                }
                if matches!(said.0, Say::Tell(_))
                    && let Some(making) = &mut this.making
                {
                    // Whatever didn't work, it can be tried again.
                    making.sent = false;
                }
            }),
            cx.on_release(move |_, cx| {
                closing.update(cx, |model, cx| {
                    model.with(cx, |boards, now| {
                        boards.stop_search(view);
                        boards.tick(now)
                    });
                });
            }),
        ];
        Self {
            desk,
            view,
            words,
            mine: false,
            archived: false,
            old: false,
            making: None,
            picker,
            begins: false,
            made: None,
            page: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    pub fn search_field(&self) -> Field {
        self.words.clone()
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let account = self.desk.model.read(cx).access().workspace(cx);
        let me = account.map(|account| account.kept.user.clone());
        let wanted = SearchCards {
            text: self.words.value(cx).trim().to_owned(),
            board: None,
            assignees: me.into_iter().filter(|_| self.mine).collect(),
            unassigned: false,
            labels: vec![],
            priorities: vec![],
            archived: self.archived,
            before: None,
        };
        let view = self.view;
        let desk = self.desk.clone();
        desk.with(cx, |boards, now| boards.find_cards(view, wanted, now));
    }

    // A new board.

    fn make(&mut self, cx: &mut Context<Self>) {
        let name = Field::line(self.desk.id("new.name"), "Name of the board", cx);
        let follows = name.observe(cx, |_, cx| cx.notify());
        self.making = Some(Making {
            name,
            private: false,
            members: vec![],
            sent: false,
            _follows: follows,
        });
        self.begins = true;
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let Some(making) = &mut self.making else {
            return;
        };
        let name = making.name.value(cx).to_string();
        if name.trim().is_empty() || making.sent {
            return;
        }
        making.sent = true;
        let private = making.private;
        let members = making.members.iter().filter(|_| private);
        let members = members.cloned().collect();
        let desk = self.desk.clone();
        desk.with(cx, |boards, now| {
            boards.create_board(&name, private, members, now)
        });
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let making = self.making.as_ref().map(|making| making.name.clone());
        if enters(event, &self.words, w, cx) {
            self.look(cx);
        } else if making.is_some_and(|name| enters(event, &name, w, cx)) {
            self.create(cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    // Drawing.

    fn board(&self, board: &BoardSummary, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.desk.colors(cx);
        let name = if board.name.is_empty() {
            "A board that can’t be read".to_owned()
        } else {
            board.name.clone()
        };
        let private = board.private.then(|| "private".to_owned());
        let spoken = sentence([name.clone()].into_iter().chain(private));
        let id = self.desk.id(&format!("home.{}", board.id));
        let (desk, own) = (self.desk.clone(), board.id.clone());
        kit::entry(colors, id, spoken)
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(kit::text(name).flex_1().min_w_0().truncate())
                    .when(board.private, |x| x.child(tag(colors, "Private"))),
            )
            .on_click(move |event, w, cx| desk.go("board", &own, event, w, cx))
    }

    fn new_board(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let making = self.making.as_ref()?;
        let colors = self.desk.colors(cx);
        let ready = !making.sent && !making.name.value(cx).trim().is_empty();
        let words = if making.sent { "Creating…" } else { "Create" };
        let people = making.private.then(|| {
            let choose = |this: &mut Self, person: Id, on: bool, cx: &mut Context<Self>| {
                if let Some(making) = &mut this.making {
                    making.members.retain(|own| *own != person);
                    if on {
                        making.members.push(person);
                    }
                }
                cx.notify();
            };
            let picker = self.picker.read(cx);
            picker.show(None, &making.members, choose, w, cx)
        });
        Some(
            col()
                .w_full()
                .gap_3()
                .p_4()
                .rounded(kit::space(2))
                .border_1()
                .border_color(kit::color(colors.border))
                .child(kit::section(self.desk.id("new.title"), "New board"))
                .child(making.name.show(colors, w, cx))
                .child(
                    toggle(
                        colors,
                        self.desk.id("new.private"),
                        "Private: only people you add and whoever manages boards can see it",
                        making.private,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(making) = &mut this.making {
                            making.private = !making.private;
                            if making.private {
                                this.picker.update(cx, |picker, cx| picker.begin(cx));
                            }
                        }
                        cx.notify();
                    })),
                )
                .children(people)
                .child(
                    row()
                        .gap_2()
                        .child(
                            kit::button(
                                colors,
                                self.desk.id("new.create"),
                                words,
                                Kind::Main,
                                ready,
                            )
                            .when(ready, |x| {
                                x.on_click(cx.listener(|this, _, _, cx| this.create(cx)))
                            }),
                        )
                        .child(
                            kit::button(
                                colors,
                                self.desk.id("new.cancel"),
                                "Cancel",
                                Kind::Other,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.making = None;
                                cx.notify();
                            })),
                        ),
                ),
        )
    }

    fn hit(&self, hit: &CardHit, boards: &Boards, now: i64, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.desk.colors(cx);
        let name = title(&hit.card);
        let board = boards.listed(&hit.board).map(|board| board.name.clone());
        let mut facts: Vec<String> = board.into_iter().collect();
        if hit.card.priority != Priority::None {
            facts.push(priority_name(hit.card.priority).to_owned());
        }
        facts.extend(hit.card.due_at.map(|at| due(at, now).0));
        let facts = sentence(facts);
        let id = self.desk.id(&format!("hit.{}", hit.card.id));
        let (desk, own) = (self.desk.clone(), hit.card.id.clone());
        kit::entry(colors, id, sentence([name.to_string(), facts.clone()]))
            .child(kit::text(name))
            .child(kit::muted(colors, facts))
            .on_click(move |event, w, cx| desk.go("card", &own, event, w, cx))
    }

    fn search(&self, boards: &Boards, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let found = boards.search(self.view);
        let (words, problem) = outcome(found, boards.is_online());
        let now = self.desk.now(cx).server;
        let hits = found.into_iter().flat_map(|search| &search.hits);
        let hits: Vec<_> = hits.map(|hit| self.hit(hit, boards, now, cx)).collect();
        let more = found.is_some_and(|search| search.has_more() && !search.is_busy);
        let option =
            |id: &str, words: &'static str, on: bool| toggle(colors, self.desk.id(id), words, on);
        col()
            .w_full()
            .gap_2()
            .child(kit::section(self.desk.id("search.title"), "Find cards"))
            .child(
                row()
                    .items_end()
                    .gap_2()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(self.words.show(colors, w, cx)),
                    )
                    .child(
                        kit::button(
                            colors,
                            self.desk.id("search.go"),
                            "Search",
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.look(cx))),
                    ),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        option("search.mine", "Only mine", self.mine)
                            .w(kit::space(48))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mine = !this.mine;
                                cx.notify();
                            })),
                    )
                    .child(
                        option("search.archived", "Archived ones", self.archived)
                            .w(kit::space(48))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.archived = !this.archived;
                                cx.notify();
                            })),
                    ),
            )
            .child(kit::status(
                colors,
                self.desk.id("search.state"),
                words,
                problem,
            ))
            .children(hits)
            .when(more, |x| {
                x.child(
                    row().child(
                        kit::button(
                            colors,
                            self.desk.id("search.more"),
                            "Go on searching",
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let view = this.view;
                            let desk = this.desk.clone();
                            desk.with(cx, |boards, now| boards.find_more(view, now));
                        })),
                    ),
                )
            })
    }
}

impl Focusable for HomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.page.clone()
    }
}

impl Render for HomeView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(board) = self.made.take() {
            let desk = self.desk.clone();
            desk.show(crate::route("board", &board), w, cx);
        }
        if std::mem::take(&mut self.begins)
            && let Some(making) = &self.making
        {
            w.focus(&making.name.focus_handle(cx), cx);
        }
        let colors = self.desk.colors(cx);
        let page = div()
            .id(self.desk.id("home"))
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.page)
            .on_key_down(cx.listener(Self::key));
        let Some(boards) = self.desk.boards(cx) else {
            return page;
        };
        let fresh = boards.fresh();
        if let Fresh::Gone(why) = fresh {
            let words = kit::status(colors, self.desk.id("gone"), why.clone(), false);
            return page.child(div().p_6().child(words));
        }
        let age = self.desk.age(fresh, boards.is_reading(), cx);
        let age = age.map(|age| kit::status(colors, self.desk.id("age"), age, false));
        let all = boards.list();
        let own: Vec<_> = shown(all, false).map(|one| self.board(one, cx)).collect();
        let none = own.is_empty() && *fresh != Fresh::Loading;
        let has_old = shown(all, true).next().is_some();
        let old: Vec<_> = shown(all, true)
            .filter(|_| self.old)
            .map(|one| self.board(one, cx))
            .collect();
        let makes = boards.may_create(self.desk.now(cx)).is_ok();
        let new = makes && self.making.is_none();
        page.child(
            col()
                .w_full()
                .max_w(kit::space(160))
                .mx_auto()
                .p_6()
                .gap_4()
                .child(
                    row()
                        .gap_2()
                        .child(
                            kit::title(self.desk.id("title"), "Boards")
                                .flex_1()
                                .min_w_0(),
                        )
                        .when(new, |x| {
                            x.child(
                                kit::button(
                                    colors,
                                    self.desk.id("new"),
                                    "New board",
                                    Kind::Main,
                                    true,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.make(cx))),
                            )
                        }),
                )
                .children(age)
                .children(self.new_board(w, cx))
                .when(none, |x| {
                    let id = self.desk.id("none");
                    x.child(kit::paragraph(id, "There is no board yet."))
                })
                .children(own)
                .when(has_old, |x| {
                    x.child(
                        kit::fold(colors, self.desk.id("old"), "Archived boards", self.old)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.old = !this.old;
                                cx.notify();
                            })),
                    )
                })
                .children(old)
                .child(self.search(boards, w, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_says_what_it_has_not_looked_at() {
        let id = |text: &str| Id::new(text).unwrap();
        assert!(outcome(None, false).0.contains("connection"));
        let mut search = Search::default();
        assert_eq!(outcome(Some(&search), true).0, "No card was found.");
        search.is_busy = true;
        assert_eq!(outcome(Some(&search), true).0, "Searching…");
        search.problem = Some("Later.".into());
        assert_eq!(outcome(Some(&search), true), ("Later.".into(), true));
        let boards = [("a", false), ("b", true)].map(|(name, archived)| BoardSummary {
            id: id(name),
            name: name.into(),
            private: false,
            archived,
            updated_at: 1,
        });
        let names = |old| {
            shown(&boards, old)
                .map(|one| &*one.name)
                .collect::<String>()
        };
        assert_eq!((names(false), names(true)), ("a".into(), "b".into()));
    }
}
