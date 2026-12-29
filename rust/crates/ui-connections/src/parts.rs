//! What the pages here have in common.

use aulora_api::Failure;
use aulora_client_connections::github::Named;
use aulora_client_connections::{
    day::{Offset, local},
    words::{ago, as_of},
};
use aulora_connections::{Letter, List, Loaded, Services, Standing, UNREADABLE, Wish};
use aulora_feature::HostAccount as _;
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    App, ClickEvent, ClipboardItem, Context, Div, Entity, SharedString, Stateful, Window, div,
    prelude::*,
};

use crate::{
    github::clock,
    model::{Model, press},
};

const NOBODY: &str = "Nobody is signed in here.";

/// A page that shows something of the account that its tab belongs to.
pub trait OfAccount: Sized + 'static {
    fn host(&self) -> &Host;
    fn model(&self) -> Option<&Entity<Model>>;
    /// The account is there now, or it is there again under another number.
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>);
}

/// Finds the account of a page, whenever it is drawn. A tab can be there before anybody is
/// signed in, such as after a restart. Nothing of the window can be asked while the shell
/// opens a screen, and nothing can be changed while it draws, so the page follows its account
/// right after that. Returns what to say as long as there is nothing else.
pub fn find_account<V: OfAccount>(page: &V, cx: &mut Context<V>) -> &'static str {
    let there = page.host().account(cx).map(|access| access.number());
    let own = page.model().map(|model| model.read(cx).access().number());
    if there.is_none() || there == own {
        return NOBODY;
    }
    let this = cx.weak_entity();
    cx.defer(move |cx| {
        // The tab may be gone.
        let _ = this.update(cx, |this, cx| {
            if let Some(access) = this.host().account(cx) {
                let model = Model::open(&access, cx);
                this.attach(model, cx);
                cx.notify();
            }
        });
    });
    "Loading…"
}

/// The look of one page: its colors, and IDs that no other tab has.
#[derive(Clone)]
pub struct Look {
    pub host: Host,
    pub colors: &'static Palette,
    page: &'static str,
}

impl Look {
    pub fn new(host: &Host, page: &'static str, cx: &App) -> Self {
        Self {
            host: host.clone(),
            colors: host.colors(cx),
            page,
        }
    }

    pub fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("{}.{name}", self.page))
    }

    /// A button that can be pressed.
    pub fn button(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        kit::button(self.colors, self.id(name), words, kind, true).on_click(press)
    }

    /// One that says that it waits.
    pub fn waiting(&self, name: &str, words: impl Into<SharedString>) -> Stateful<Div> {
        kit::button(self.colors, self.id(name), words, Kind::Other, false)
    }

    /// One of several choices of which one is on.
    pub fn choice(
        &self,
        name: &str,
        words: &'static str,
        on: bool,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let kind = if on { Kind::Main } else { Kind::Other };
        kit::button(self.colors, self.id(name), words, kind, true)
            .aria_toggled(on.into())
            .on_click(press)
    }

    /// A paragraph that everybody can read, also with a screen reader.
    pub fn text(&self, name: &str, words: impl Into<SharedString>) -> Div {
        kit::paragraph(self.id(name), words)
    }

    /// The same for a line that matters less.
    pub fn note(&self, name: &str, words: impl Into<SharedString>) -> Div {
        kit::note(self.colors, self.id(name), words)
    }

    /// Only for the eye. Whatever it is in has to say the same.
    pub fn muted(&self, words: impl Into<SharedString>) -> Div {
        kit::muted(self.colors, words)
    }

    pub fn status(&self, name: &str, words: impl Into<SharedString>) -> Stateful<Div> {
        kit::status(self.colors, self.id(name), words, false)
    }

    pub fn problem(&self, name: &str, words: impl Into<SharedString>) -> Stateful<Div> {
        kit::status(self.colors, self.id(name), words, true)
    }

    /// The upper part of a page, above what scrolls.
    pub fn head(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(self.colors.border))
    }

    /// Nobody can say what was typed there before. Nothing takes its place before somebody has
    /// chosen that. Nothing if the draft can be read.
    pub fn unknown(&self, model: &Entity<Model>, services: &Services, draft: &str) -> Option<Div> {
        let own = draft.to_owned();
        let start = press(model, move |services, accounts, now| {
            services.start_without_draft(accounts, &own, now)
        });
        services.is_draft_unknown(draft).then(|| {
            stack()
                .child(self.problem("draft.unknown", UNREADABLE))
                .child(line().child(self.button(
                    "draft.without",
                    "Start without the earlier draft",
                    Kind::Other,
                    start,
                )))
        })
    }

    /// The part that scrolls.
    pub fn body(&self, name: &str) -> Stateful<Div> {
        div()
            .id(self.id(name))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_6()
            .py_4()
            .gap_4()
    }

    /// What was said last, with a way to put it away.
    pub fn notice(&self, model: &Entity<Model>, cx: &App) -> Option<Div> {
        let words = model.read(cx).notice()?;
        let own = model.clone();
        Some(
            line()
                .child(self.problem("notice", words).flex_1())
                .child(
                    self.button("notice.close", "Close", Kind::Quiet, move |_, _, cx| {
                        own.update(cx, Model::hush);
                    }),
                ),
        )
    }

    /// Comments or changes that aren't done yet, and those that were refused.
    pub fn letters<'a>(
        &self,
        model: &Entity<Model>,
        services: &Services,
        letters: impl Iterator<Item = &'a Letter>,
        cx: &App,
    ) -> Vec<Div> {
        letters
            .map(|letter| self.letter(model, services, letter, cx))
            .collect()
    }

    fn letter(&self, model: &Entity<Model>, services: &Services, letter: &Letter, cx: &App) -> Div {
        let words = format!("{}. {}", letter.wish.words(), letter.standing.words());
        let refused = matches!(letter.standing, Standing::Refused(_));
        let name = format!("letter.{}", letter.op);
        let shown = kit::status(self.colors, self.id(&name), words, refused);
        let row = line().child(shown.flex_1());
        if !refused {
            return row;
        }
        let (again, gone) = (letter.op.clone(), letter.op.clone());
        let other = services.other_author(letter).map(str::to_owned);
        // Everybody sees who has written it, so nobody becomes that with one press.
        let asked = other
            .clone()
            .zip(model.read(cx).question())
            .filter(|(now, (op, name))| *op == letter.op && now == name);
        if let Some((name, _)) = asked {
            let words = "You wrote this with another GitHub account.";
            let send = format!("Send as {name}");
            let title = format!("{words} Send it as {name}?");
            let id = format!("letter.{}", letter.op);
            let keep = model.clone();
            // The first button is where the one was that asked, so pressing twice sends nothing.
            return stack()
                .child(self.problem(&format!("{id}.question"), title))
                .child(
                    line()
                        .child(self.button(
                            &format!("{id}.again"),
                            "Keep it here",
                            Kind::Other,
                            move |_, _, cx| keep.update(cx, Model::stop_asking),
                        ))
                        .child(self.button(
                            &format!("{id}.yes"),
                            send,
                            Kind::Main,
                            press(model, move |services, accounts, now| {
                                services.send_as(accounts, &again, &name, now)
                            }),
                        )),
                );
        }
        let copies = match &letter.wish {
            Wish::Delete { .. } => false,
            Wish::Respond { note, .. } => !note.is_empty(),
            _ => true,
        };
        let copy = copies.then(|| {
            let (model, wish) = (model.clone(), letter.wish.clone());
            self.button(
                &format!("{name}.copy"),
                "Copy",
                Kind::Other,
                move |_, _, cx| {
                    let (offset, now) = clock(&model, cx);
                    if let Some(text) = wish.text(local(now, &offset).0, &offset) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                },
            )
        });
        let again = match other {
            None => self.button(
                &format!("{name}.again"),
                "Try again",
                Kind::Other,
                press(model, move |services, accounts, now| {
                    services.try_again(accounts, &again, now)
                }),
            ),
            Some(other) => {
                let model = model.clone();
                self.button(
                    &format!("{name}.again"),
                    format!("Send as {other}"),
                    Kind::Other,
                    move |_, _, cx| {
                        let (op, name) = (again.clone(), other.clone());
                        model.update(cx, |model, cx| model.ask(op, name, cx));
                    },
                )
            }
        };
        let row = row.child(again).children(copy).child(self.button(
            &format!("{name}.discard"),
            "Discard",
            Kind::Quiet,
            press(model, move |services, accounts, now| {
                services.give_up(accounts, &gone, now)
            }),
        ));
        // The title of an event is in the words already.
        let body = match &letter.wish {
            Wish::Comment { body, .. } => Some(self.note(&format!("{name}.text"), body.clone())),
            _ => None,
        };
        stack().gap_1().child(row).children(body)
    }
}

/// Several of them, one below the other.
pub fn paragraphs(look: &Look, name: &str, all: Vec<String>) -> Vec<Div> {
    let all = all.into_iter().enumerate();
    all.map(|(at, words)| look.text(&format!("{name}.{at}"), words))
        .collect()
}

/// Things beside each other, on more lines if they don't fit.
pub fn line() -> Div {
    div().flex().flex_wrap().items_center().gap_2().w_full()
}

pub fn stack() -> Div {
    div().flex().flex_col().gap_2().w_full()
}

/// How what is shown stands to what there is.
#[derive(Clone, Copy)]
pub struct Age<'a> {
    pub at: Option<i64>,
    pub loading: bool,
    pub problem: Option<&'a Failure>,
}

impl<'a> Age<'a> {
    pub fn of<T>(one: &'a Loaded<T>) -> Self {
        Self {
            at: one.at(),
            loading: one.is_loading(),
            problem: one.problem(),
        }
    }

    pub fn of_list<T: Named>(one: &'a List<T>) -> Self {
        Self {
            at: one.at(),
            loading: one.is_loading(),
            problem: one.problem(),
        }
    }

    /// Whether what is shown is what there is, how old it is otherwise, and why.
    pub fn words(self, online: bool, now: i64, offset: Offset) -> String {
        let old = as_of(self.at, now, offset);
        match (self.problem, self.at) {
            (Some(problem), Some(_)) => format!("{} {old}.", problem.message),
            (Some(problem), None) => problem.message.clone(),
            (None, _) if !online => format!("You’re offline. {old}."),
            (None, None) => "Loading…".into(),
            (None, Some(_)) if self.loading => format!("Loading… {old}."),
            (None, Some(at)) => format!("Updated {}", ago(at, now, offset)),
        }
    }
}

/// Where a click opens something.
pub fn place_of(event: &ClickEvent, cx: &App) -> Place {
    let modifiers = event.modifiers();
    if modifiers.secondary(cx) {
        Place::NewTab
    } else if modifiers.shift {
        Place::OtherPane
    } else {
        Place::Here
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Code;

    #[test]
    fn it_never_shows_old_content_as_new() {
        let failure = Failure {
            code: Code::Unavailable,
            message: "GitHub doesn’t answer.".into(),
            retry_after_ms: None,
        };
        let now = 1_800_000_000_000;
        let words = |at, loading, problem, online| {
            let age = Age {
                at,
                loading,
                problem,
            };
            age.words(online, now, &|_| 0)
        };
        let hour = Some(now - 3_600_000);
        assert_eq!(words(None, true, None, true), "Loading…");
        assert_eq!(words(hour, false, None, true), "Updated 1 hour ago");
        assert_eq!(
            words(hour, false, None, false),
            "You’re offline. Last updated 1 hour ago."
        );
        assert_eq!(
            words(hour, false, Some(&failure), true),
            "GitHub doesn’t answer. Last updated 1 hour ago."
        );
        assert_eq!(
            words(None, false, None, false),
            "You’re offline. Not loaded yet."
        );
    }
}
