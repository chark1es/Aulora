//! One issue or pull request: what it says, what people said about it, and its changes.

use std::collections::BTreeSet;

use aulora_api::{
    access::{Addon, Permission},
    github::{Detail, File, Kind as Sort, ReviewComment},
};
use aulora_client_connections::{
    day::{Offset, read_moment},
    github::{Said, change, mergeable, no_lines, size, state, talk, threads, verdict},
    patch::{self, lines},
    words::ago,
};
use aulora_connections::{Services, Subject, Thread, Wish, comment_draft};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Stateful,
    Subscription, Window, div, prelude::*,
};

use crate::{
    github::{Page, clock, is_connected, page, to, unconnected},
    make::{Closed, MakeCard},
    model::{Model, press},
    parts::{Age, Look, OfAccount, find_account, line, stack},
    written::Written,
};

/// More lines of one file are only shown when someone wants them.
const FEW: usize = 400;

pub struct ThreadView {
    model: Option<Entity<Model>>,
    host: Host,
    subject: Subject,
    comment: Written,
    /// Somebody wants to send it, and it wasn't surely begun with the GitHub account of this name. It
    /// waits for their yes.
    asks: Option<String>,
    /// Whether the changes are shown instead of the conversation.
    changes: bool,
    /// The files that are open, and those of which every line is shown.
    open: BTreeSet<String>,
    whole: BTreeSet<String>,
    focus: FocusHandle,
    /// Someone makes a card from this.
    makes: Option<(Entity<MakeCard>, Subscription)>,
    _types: Subscription,
    _follows: Option<Subscription>,
}

impl ThreadView {
    pub fn new(host: Host, subject: Subject, cx: &mut Context<Self>) -> Self {
        let field = Field::text(host.control_id("thread.comment"), "Write a comment", 4, cx);
        let types = field.observe(cx, |this: &mut Self, cx| {
            if let Some(model) = &this.model {
                this.comment.typed(model, cx);
            }
            cx.notify();
        });
        Self {
            comment: Written::new(field, comment_draft(&subject)),
            asks: None,
            model: None,
            host,
            subject,
            changes: false,
            open: BTreeSet::new(),
            whole: BTreeSet::new(),
            focus: cx.focus_handle().tab_stop(true),
            makes: None,
            _types: types,
            _follows: None,
        }
    }

    /// Asks for the page, once its connection is there.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let (subject, changes) = (self.subject.clone(), self.changes);
        cx.defer(move |cx| {
            let Some(services) = model.read(cx).services(cx) else {
                return;
            };
            let thread = services.github().thread(&subject);
            let fresh = thread.is_none();
            let files = thread.is_some_and(|thread| {
                let files = &thread.files;
                files.at().is_none() && !files.is_loading() && files.problem().is_none()
            });
            let files = files && changes;
            if !is_connected(services) || (!fresh && !files) {
                return;
            }
            model.update(cx, |model, cx| {
                if fresh {
                    model.drive(cx, |services, accounts, now| {
                        services.open_thread(accounts, &subject, false, now)
                    });
                }
                if files {
                    model.drive(cx, |services, accounts, now| {
                        services.open_files(accounts, &subject, now)
                    });
                }
            });
        });
    }

    fn show(&mut self, changes: bool, cx: &mut Context<Self>) {
        self.changes = changes;
        self.look(cx);
        cx.notify();
    }

    /// The name of the GitHub account that is connected now, and why somebody has to be asked before
    /// this comment goes out with it.
    fn other_name(&self, model: &Entity<Model>, cx: &App) -> Option<(String, &'static str)> {
        let services = model.read(cx).services(cx)?;
        let (name, why) = services.other_commenter(&self.subject)?;
        Some((name.to_owned(), why))
    }

    /// Asks first if somebody else would be its author. Pressing twice sends nothing then.
    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        self.comment.typed(model, cx);
        self.asks = self.other_name(model, cx).map(|(name, _)| name);
        if self.asks.is_none() {
            self.leave(None, cx);
        }
        cx.notify();
    }

    /// `name` is the account that somebody has read and said yes to.
    fn leave(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        self.asks = None;
        self.comment.typed(model, cx);
        let subject = self.subject.clone();
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| match &name {
                Some(name) => services.comment_as(accounts, &subject, name, now),
                None => services.comment(accounts, &subject, now),
            });
        });
        self.comment.follow(model, cx);
        cx.notify();
    }

    fn make_card(&mut self, url: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let form = MakeCard::open(&self.host, model, url, w, cx);
        let focus = self.focus.clone();
        let window = w.window_handle();
        let closes = cx.subscribe(&form, move |this, _, closed: &Closed, cx| {
            this.makes = None;
            cx.notify();
            if matches!(closed, Closed::Made) {
                return;
            }
            let focus = focus.clone();
            // What had the keyboard is gone.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, w, cx| w.focus(&focus, cx));
            });
        });
        self.makes = Some((form, closes));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let writes = self.comment.field.focus_handle(cx).is_focused(w);
        if writes && stroke.key == "enter" && stroke.modifiers.secondary(cx) && !event.is_held {
            self.send(cx);
            cx.stop_propagation();
        }
    }

    /// What it is, and how it stands.
    fn top(
        &self,
        look: &Look,
        detail: &Detail,
        makes_cards: bool,
        now: i64,
        offset: Offset,
        cx: &Context<Self>,
    ) -> Div {
        let one = &detail.item;
        let when = |text: &str| read_moment(text).map(|at| ago(at, now, offset));
        let mut about = vec![state(one.state, one.draft).to_owned()];
        if let Some(author) = &one.author {
            let when = when(&detail.created_at).unwrap_or_default();
            about.push(format!("opened by {author} {when}"));
        }
        about.extend(when(&one.updated_at).map(|when| format!("changed {when}")));
        let people = |what: &str, names: &[String]| {
            let name = format!("people.{what}");
            (!names.is_empty()).then(|| look.note(&name, format!("{what}: {}", names.join(", "))))
        };
        let pull = detail.pull.as_ref().map(|pull| {
            stack()
                .gap_1()
                .child(look.note(
                    "branches",
                    format!("{} into {}. {}.", pull.head, pull.base, size(pull)),
                ))
                .children(mergeable(one, pull).map(|words| look.note("mergeable", words)))
                .children(people("Reviewers", &pull.reviewers))
        });
        let host = self.host.clone();
        let url = one.url.clone();
        let repository = Page::Repository(self.subject.repository.clone());
        let card = (makes_cards && self.makes.is_none()).then(|| {
            let url = one.url.clone();
            let make = cx.listener(move |this: &mut Self, _, w, cx| {
                this.make_card(url.clone(), w, cx);
            });
            look.button("card", "Make a card", Kind::Quiet, make)
        });
        stack()
            .child(kit::title(
                look.id("title"),
                format!("{} #{}", one.title, one.number),
            ))
            .child(look.note("about", about.join(" · ")))
            .children(pull)
            .children(people("Assigned to", &detail.assignees))
            .children(people("Labels", &one.labels))
            .child(
                line()
                    .child(look.button(
                        "repository",
                        self.subject.repository.clone(),
                        Kind::Quiet,
                        to(look, &repository),
                    ))
                    .child(
                        look.button("open", "Open on GitHub", Kind::Quiet, move |_, _, cx| {
                            host.open_external(&url, cx);
                        }),
                    )
                    .children(card),
            )
    }

    /// The description, then everything that was said, in the order of time.
    fn conversation(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        thread: &Thread,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (offset, now) = clock(model, cx);
        let body = thread.detail.get().map(|detail| {
            let body = detail.body.trim();
            look.text(
                "body",
                match body {
                    "" => "No description.".to_owned(),
                    body => body.to_owned(),
                },
            )
        });
        let said = talk(thread.comments.items(), thread.reviews.items());
        let said: Vec<_> = said
            .iter()
            .enumerate()
            .map(|(at, one)| self.said(look, at, *one, now, &offset))
            .collect();
        let lines = threads(thread.lines.items());
        let lines: Vec<_> = lines
            .iter()
            .map(|thread| self.on_line(look, thread, now, &offset))
            .collect();
        let more = [
            thread.comments.pages().next(),
            thread.reviews.pages().next(),
            thread.lines.pages().next(),
        ];
        let pull = self.subject.kind == Sort::Pull;
        let begun = thread.comments.pages().is_begun();
        // The others are only asked for with a pull request.
        let more = begun && (more[0].is_some() || pull && more[1].or(more[2]).is_some());
        let busy = thread.comments.is_loading() || thread.reviews.is_loading();
        let more = more.then(|| {
            if busy {
                return look.waiting("more", "Loading…");
            }
            let subject = self.subject.clone();
            let press = press(model, move |services, accounts, now| {
                services.more_talk(accounts, &subject, now)
            });
            look.button("more", "Show more comments", Kind::Other, press)
        });
        let problems = [
            thread.comments.problem(),
            thread.reviews.problem(),
            thread.lines.problem(),
        ];
        let problem = problems.into_iter().flatten().next();
        let own = services.letters().iter().filter(|letter| {
            let Wish::Comment {
                repository, number, ..
            } = &letter.wish
            else {
                return false;
            };
            *number == self.subject.number
                && repository.eq_ignore_ascii_case(&self.subject.repository)
        });
        look.body("conversation")
            .children(body)
            .children(said)
            .when(!lines.is_empty(), |x| {
                x.child(kit::section(look.id("lines"), "On lines of the changes"))
                    .children(lines)
            })
            .children(problem.map(|failure| look.problem("talk.problem", failure.message.clone())))
            .children(more)
            .children(look.letters(model, services, own, cx))
    }

    fn said(
        &self,
        look: &Look,
        at: usize,
        one: Said<'_>,
        now: i64,
        offset: Offset,
    ) -> Stateful<Div> {
        let when = one.at().map(|at| ago(at, now, offset)).unwrap_or_default();
        let (what, body) = match one {
            Said::Comment(comment) => ("commented", comment.body.trim()),
            Said::Review(review) => (verdict(review), review.body.trim()),
        };
        let head = format!("{} · {what} {when}", one.author());
        self.entry(look, &format!("said.{at}"), head, body)
    }

    fn entry(&self, look: &Look, name: &str, head: String, body: &str) -> Stateful<Div> {
        div()
            .id(look.id(name))
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded(kit::space(1))
            .border_1()
            .border_color(kit::color(look.colors.border))
            .child(look.note(&format!("{name}.head"), head))
            .when(!body.is_empty(), |x| {
                x.child(look.text(&format!("{name}.body"), body.to_owned()))
            })
    }

    fn on_line(&self, look: &Look, thread: &[&ReviewComment], now: i64, offset: Offset) -> Div {
        let first = thread[0];
        let place = match first.line {
            Some(line) => format!("{}, line {line}", first.path),
            None => format!("{}, on a line that has changed since", first.path),
        };
        let all = thread.iter().map(|one| {
            let when = read_moment(&one.created_at).map(|at| ago(at, now, offset));
            let author = one.author.as_deref().unwrap_or("ghost");
            let head = format!("{author} · {}", when.unwrap_or_default());
            self.entry(look, &format!("line.{}", one.id), head, one.body.trim())
        });
        let all: Vec<_> = all.collect();
        stack()
            .child(look.note(&format!("line.{}.place", first.id), place))
            .children(all)
    }

    /// The changed files.
    fn files(
        &self,
        look: &Look,
        model: &Entity<Model>,
        thread: &Thread,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let files = &thread.files;
        let all: Vec<_> = files
            .items()
            .iter()
            .enumerate()
            .map(|(at, file)| self.file(look, at, file, cx))
            .collect();
        let more = files.pages().next().filter(|_| files.pages().is_begun());
        let more = more.map(|_| {
            if files.is_loading() {
                return look.waiting("files.more", "Loading…");
            }
            let subject = self.subject.clone();
            let press = press(model, move |services, accounts, now| {
                services.more_files(accounts, &subject, now)
            });
            look.button("files.more", "Show more files", Kind::Other, press)
        });
        let waits = files.is_loading() && files.items().is_empty();
        let problem = files.problem().map(|failure| {
            let subject = self.subject.clone();
            let again = press(model, move |services, accounts, now| {
                services.open_files(accounts, &subject, now)
            });
            line()
                .child(
                    look.problem("files.problem", failure.message.clone())
                        .flex_1(),
                )
                .child(look.button("files.again", "Try again", Kind::Other, again))
        });
        look.body("files")
            .when(waits, |x| x.child(look.status("files.wait", "Loading…")))
            .children(problem)
            .children(all)
            .children(more)
    }

    fn file(&self, look: &Look, at: usize, file: &File, cx: &Context<Self>) -> Div {
        let open = self.open.contains(&file.path);
        let mut words = match &file.previous_path {
            Some(old) => format!("{old} → {}", file.path),
            None => file.path.clone(),
        };
        words.push_str(&format!(
            " · {} · +{} −{}",
            change(file),
            file.additions,
            file.deletions
        ));
        let path = file.path.clone();
        let head = kit::fold(look.colors, look.id(&format!("file.{at}")), words, open).on_click(
            cx.listener(move |this, _, _, cx| {
                if !this.open.remove(&path) {
                    this.open.insert(path.clone());
                }
                cx.notify();
            }),
        );
        let body = open.then(|| match no_lines(file) {
            Some(why) => stack().child(look.note(&format!("file.{at}.why"), why)),
            None => self.patch(look, at, file, cx),
        });
        stack().child(head).children(body)
    }

    fn patch(&self, look: &Look, at: usize, file: &File, cx: &Context<Self>) -> Div {
        let all = lines(file.patch.as_deref().unwrap_or_default());
        let whole = self.whole.contains(&file.path);
        let count = if whole { all.len() } else { all.len().min(FEW) };
        let rest = all.len() - count;
        let rows = all[..count].iter().enumerate().map(|(row, one)| {
            let colors = look.colors;
            let sign = match one.kind {
                patch::Kind::Added => "+",
                patch::Kind::Removed => "−",
                _ => " ",
            };
            let number = |number: Option<u32>| {
                let number = number.map(|number| number.to_string());
                div()
                    .flex_none()
                    .w(kit::space(10))
                    .text_color(kit::color(colors.text_muted))
                    .child(number.unwrap_or_default())
            };
            let place = one.new.or(one.old).map(|line| format!(", line {line}"));
            let name = format!(
                "{}{}: {}",
                one.kind.name(),
                place.unwrap_or_default(),
                one.text
            );
            div()
                .id(look.id(&format!("file.{at}.{row}")))
                .role(gpui::Role::ListItem)
                .aria_label(name)
                .flex()
                .w_full()
                .text_size(kit::small())
                .when(one.kind == patch::Kind::Added, |x| {
                    x.bg(kit::color(colors.surface_2))
                        .border_l_2()
                        .border_color(kit::color(colors.success))
                })
                .when(one.kind == patch::Kind::Removed, |x| {
                    x.bg(kit::color(colors.surface_2))
                        .border_l_2()
                        .border_color(kit::color(colors.danger))
                })
                .when(
                    matches!(one.kind, patch::Kind::Place | patch::Kind::Note),
                    |x| x.text_color(kit::color(colors.text_muted)),
                )
                .child(number(one.old))
                .child(number(one.new))
                .child(div().flex_none().w(kit::space(3)).child(sign))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(one.text.replace('\t', "    ")),
                )
        });
        let rows: Vec<_> = rows.collect();
        let path = file.path.clone();
        let more = (rest > 0).then(|| {
            look.button(
                &format!("file.{at}.whole"),
                format!("Show {rest} more lines"),
                Kind::Other,
                cx.listener(move |this, _, _, cx| {
                    this.whole.insert(path.clone());
                    cx.notify();
                }),
            )
        });
        stack().gap_0().children(rows).children(more)
    }

    /// Where someone writes.
    fn foot(&self, look: &Look, model: &Entity<Model>, w: &Window, cx: &Context<Self>) -> Div {
        let services = model.read(cx).services(cx);
        let unknown = services
            .and_then(|services| look.unknown(model, services, &comment_draft(&self.subject)));
        if let Some(unknown) = unknown {
            return div()
                .flex_none()
                .px_6()
                .py_3()
                .border_t_1()
                .border_color(kit::color(look.colors.border))
                .child(unknown);
        }
        let other = self.other_name(model, cx);
        if let Some((name, why)) = other.filter(|(name, _)| self.asks.as_ref() == Some(name)) {
            let words = format!("{why} Send it as {name}?");
            let send = format!("Send as {name}");
            let keep = cx.listener(|this: &mut Self, _, _, cx| {
                this.asks = None;
                cx.notify();
            });
            let go = cx.listener(move |this: &mut Self, _, _, cx| {
                this.leave(Some(name.clone()), cx);
            });
            return div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .border_t_1()
                .border_color(kit::color(look.colors.border))
                .child(self.comment.field.show(look.colors, w, cx))
                .child(look.problem("comment.question", words))
                .child(
                    line()
                        .child(look.button("comment.keep", "Keep it here", Kind::Other, keep))
                        .child(look.button("comment.yes", send, Kind::Main, go)),
                );
        }
        let online = services.is_some_and(Services::is_online);
        let author = services.and_then(Services::commenter);
        let author = author.map(|name| format!(" You write as {name}."));
        let empty = self.comment.field.value(cx).trim().is_empty();
        let send = if empty {
            look.waiting("send", "Comment")
        } else {
            let send = cx.listener(|this, _, _, cx| this.send(cx));
            look.button("send", "Comment", Kind::Main, send)
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_3()
            .border_t_1()
            .border_color(kit::color(look.colors.border))
            .child(self.comment.field.show(look.colors, w, cx))
            .child(
                line()
                    .child(
                        look.note(
                            "comment.about",
                            if online {
                                format!(
                                    "Everyone who can see this on GitHub sees your comment.{}",
                                    author.unwrap_or_default()
                                )
                            } else {
                                "You’re offline. Your comment is sent once you’re connected.".into()
                            },
                        )
                        .flex_1(),
                    )
                    .child(send),
            )
    }
}

/// Whether this person may add cards to boards here.
fn makes_cards(model: &Entity<Model>, cx: &App) -> bool {
    let account = model.read(cx).access().workspace(cx);
    let lists = account.map(|account| &account.lists);
    let on = lists.and_then(|lists| lists.workspace());
    let on = on.is_some_and(|about| about.addons.contains(&Addon::Kanban));
    let me = lists.and_then(|lists| lists.me());
    on && me.is_some_and(|me| me.owner || me.permissions.has(Permission::EditKanban))
}

impl OfAccount for ThreadView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |this, model, cx| {
            this.comment.follow(&model, cx);
            this.look(cx);
            cx.notify();
        }));
        self.comment.open(&model, cx);
        self.comment.follow(&model, cx);
        self.model = Some(model);
        // One of an earlier sign-in belongs to its account.
        self.makes = None;
        self.look(cx);
    }
}

impl Focusable for ThreadView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ThreadView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "thread", cx);
        let name = Page::Thread(self.subject.clone()).title();
        let alone = |column: Div| -> AnyElement {
            kit::page(look.id("page"), name.clone())
                .track_focus(&self.focus)
                .child(column)
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(kit::column().child(look.text("missing.account", missing)));
        };
        if services.links().all().get().is_some() && !is_connected(services) {
            return alone(unconnected(
                &look,
                "Connect your GitHub account to see this. Aulora shows only what your own \
                 account can see.",
            ));
        }
        let (offset, now) = clock(model, cx);
        let nothing = Thread::default();
        let thread = services.github().thread(&self.subject).unwrap_or(&nothing);
        let age = Age::of(&thread.detail).words(services.is_online(), now, &offset);
        let subject = self.subject.clone();
        let again = press(model, move |services, accounts, now| {
            services.open_thread(accounts, &subject, true, now)
        });
        let tabs = (self.subject.kind == Sort::Pull).then(|| {
            let show = |changes| cx.listener(move |this, _, _, cx| this.show(changes, cx));
            line()
                .child(look.choice("talk", "Conversation", !self.changes, show(false)))
                .child(look.choice("changes", "Changes", self.changes, show(true)))
        });
        let detail = thread.detail.get();
        let head =
            look.head()
                .children(detail.map(|detail| {
                    self.top(&look, detail, makes_cards(model, cx), now, &offset, cx)
                }))
                .children(
                    detail
                        .is_none()
                        .then(|| kit::title(look.id("title"), name.clone())),
                )
                .child(
                    line()
                        .child(look.status("age", age).flex_1())
                        .child(look.button("again", "Refresh", Kind::Quiet, again)),
                )
                .children(tabs)
                .children(look.notice(model, cx));
        let body = if let Some((form, _)) = &self.makes {
            look.body("make").child(form.clone())
        } else if self.changes {
            self.files(&look, model, thread, cx)
        } else {
            self.conversation(&look, model, services, thread, cx)
        };
        // Without the page nobody knows what a comment would be about.
        let foot = detail
            .filter(|_| self.makes.is_none())
            .map(|_| self.foot(&look, model, w, cx));
        page(&look, head, body)
            .id(look.id("page"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .children(foot)
            .into_any_element()
    }
}
