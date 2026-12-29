//! What people say about a card, and what happened to it.

use aulora_api::{Id, board::Comment};
use aulora_boards::{FormState, NewComment, Sheet, Spot};
use aulora_client_chat::{
    Names,
    markup::{self, Block},
};
use aulora_conversation::offering::Naming;
use aulora_prose::Line;
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Focusable as _, InteractiveText, KeyDownEvent, Modifiers,
    PromptButton, PromptLevel, Role, SharedString, StyledText, Window, div, prelude::*,
};
use jiff::tz::TimeZone;

use crate::{
    card::CardView,
    desk::{Colors, col, moment, read_as, row, small},
};

/// What a card keeps for its comments.
#[derive(Default)]
pub(crate) struct Talk {
    /// Whom someone is naming in the new comment.
    naming: Option<Naming>,
    /// Whether the names of everyone who can read this have been asked for.
    named: bool,
}

/// The words with their marks, and links that open with the mouse. [`CardView::opens`] has them for
/// the keyboard.
fn said(id: &SharedString, text: &str, names: &Names, colors: Colors, host: &Host) -> Div {
    let blocks = markup::parse(text, names);
    let blocks = blocks.iter().enumerate().map(|(at, block)| match block {
        Block::Code { text, .. } => div()
            .w_full()
            .my_1()
            .p_3()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
            .child(SharedString::from(text.clone()))
            .into_any_element(),
        Block::Paragraph(spans) => {
            let line = Line::of(spans, colors);
            let styled = StyledText::new(line.text).with_highlights(line.styles);
            if line.links.is_empty() {
                return styled.into_any_element();
            }
            let (ranges, addresses): (Vec<_>, Vec<_>) = line.links.into_iter().unzip();
            let host = host.clone();
            // Mouse only: every link of a comment has a button below it.
            InteractiveText::new(SharedString::from(format!("{id}.{at}")), styled)
                .on_click(ranges, move |link, _, cx| {
                    host.open_external(&addresses[link], cx);
                })
                .into_any_element()
        }
    });
    let blocks: Vec<AnyElement> = blocks.collect();
    col().w_full().children(blocks)
}

impl CardView {
    /// Whom a comment can name: the members of a private board, or else whoever is known.
    fn names(&self, cx: &App) -> Names {
        let Some(account) = self.desk.model.read(cx).access().workspace(cx) else {
            return Names::default();
        };
        let lists = &account.lists;
        let private = self.board(cx).filter(|board| board.private);
        let people = match private {
            Some(board) => {
                let members = board.members.iter();
                let named = |id: &Id| Some((id.clone(), lists.name_of(id)?.to_owned()));
                members.filter_map(named).collect()
            }
            None => {
                let known = lists.people();
                known
                    .map(|(id, name)| (id.clone(), name.to_owned()))
                    .collect()
            }
        };
        Names {
            people,
            ..Names::default()
        }
    }

    /// The new comment has changed, or its caret has moved. Shows the names that fit.
    pub(crate) fn suggest(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.field(&Spot::Comment).map(|own| own.field.clone()) else {
            return;
        };
        let text = field.value(cx);
        if text.contains('@') && !self.talk.named {
            self.talk.named = true;
            let private = self.board(cx).filter(|board| board.private);
            let members = private.map(|board| board.members.clone());
            let access = self.desk.model.read(cx).access().clone();
            let picker = self.picker.clone();
            // The accounts can be what is speaking right now.
            cx.defer(move |cx| match members {
                Some(members) => access.meet(members, cx),
                None => picker.update(cx, |picker, cx| picker.begin(cx)),
            });
        }
        let caret = field.caret(cx);
        let mut naming = Naming::at(&text, caret, self.talk.naming.take());
        if let Some(naming) = &mut naming {
            naming.look(&self.names(cx));
        }
        let open = naming.as_ref().is_some_and(Naming::is_open);
        field.lend_arrows(open, cx);
        self.talk.naming = naming;
    }

    fn take_name(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.field(&Spot::Comment).map(|own| own.field.clone()) else {
            return;
        };
        let text = field.value(cx);
        let naming = self.talk.naming.as_ref();
        let Some((range, name)) = naming.and_then(|own| own.fill(&text, at)) else {
            return;
        };
        field.replace(range, &name, w, cx);
        // It can be the start of a longer name, and Enter should send now.
        self.suggest(cx);
        if let Some(naming) = &mut self.talk.naming {
            naming.close();
        }
        field.lend_arrows(false, cx);
        cx.notify();
    }

    /// A key for the list of names. Any other is for the field.
    pub(crate) fn naming_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let naming = self.talk.naming.as_mut();
        let Some(naming) = naming.filter(|naming| naming.is_open()) else {
            return false;
        };
        if modifiers != Modifiers::default() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "down" => naming.step(true),
            "up" => naming.step(false),
            "enter" | "tab" if !event.is_held => {
                let chosen = naming.chosen;
                self.take_name(chosen, w, cx);
            }
            "escape" => {
                naming.close();
                if let Some(own) = self.field(&Spot::Comment) {
                    own.field.clone().lend_arrows(false, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Sends the new comment, and tells those whom it names.
    pub(crate) fn send(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(cx) else { return };
        let mentions = self.names(cx).resolve(sheet.text(&Spot::Comment)).users;
        let (desk, id) = (self.desk.clone(), self.id.clone());
        desk.with(cx, |boards, now| boards.comment(&id, mentions, now));
        cx.notify();
    }

    fn ask_to_delete(&self, comment: Id, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Delete")];
        let answer = w.prompt(
            PromptLevel::Warning,
            "Delete this comment?",
            Some("It can’t be brought back."),
            &answers,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    let (desk, id) = (this.desk.clone(), this.id.clone());
                    desk.with(cx, |boards, now| boards.delete_comment(&id, &comment, now));
                });
            }
        })
        .detach();
    }

    // Drawing.

    pub(crate) fn comments(&self, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let part = self.section("comments", "Comments");
        let Some(sheet) = self.sheet(cx) else {
            return part;
        };
        let now = self.desk.now(cx);
        let writes = self.desk.boards(cx).is_some_and(|boards| {
            let may = boards.may_card(&self.id, now, |rights, card| rights.comment(card));
            may.is_ok()
        });
        let names = self.names(cx);
        let all = sheet.comments().iter();
        let all = all.map(|comment| self.comment(comment, &names, w, cx));
        let all: Vec<Div> = all.collect();
        let nothing = all.is_empty().then(|| {
            let id = self.desk.id("comments.none");
            kit::note(colors, id, "No comments yet.")
        });
        let ready = !sheet.is_loading_older();
        let older = sheet.has_older().then(|| {
            let words = if ready {
                "Show older comments"
            } else {
                "Loading…"
            };
            let id = self.desk.id("comments.older");
            row().child(
                kit::button(colors, id, words, Kind::Other, ready).when(ready, |x| {
                    x.on_click(cx.listener(|this, _, _, cx| {
                        let (desk, id) = (this.desk.clone(), this.id.clone());
                        desk.with(cx, |boards, now| boards.load_older(&id, now));
                    }))
                }),
            )
        });
        let coming = sheet.coming().iter();
        let coming: Vec<Div> = coming
            .map(|one| self.coming_comment(one, &names, cx))
            .collect();
        let nothing = nothing.filter(|_| coming.is_empty());
        part.children(writes.then(|| self.write(sheet, w, cx)))
            .children(coming)
            .children(nothing)
            .children(all)
            .children(older)
    }

    /// One's own comment that the server doesn't have yet.
    fn coming_comment(&self, one: &NewComment, names: &Names, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let number = one.number;
        let id = |part: &str| self.desk.id(&format!("coming.{part}.{number}"));
        let failed = one.problem.is_some();
        let state = one.problem.clone();
        let state = state.unwrap_or_else(|| "Not sent yet. It leaves by itself.".to_owned());
        let plain = markup::plain(&markup::parse(&one.text, names));
        let button = |part: &str, words: &'static str| {
            kit::button(colors, id(part), words, Kind::Quiet, true)
                .aria_label(format!("{words}: {plain}"))
        };
        col()
            .w_full()
            .gap_1()
            .p_3()
            .rounded(kit::space(1))
            .border_1()
            .border_color(kit::color(colors.control))
            .child(read_as(
                id("text"),
                format!("Your comment. {plain}"),
                said(&id("words"), &one.text, names, colors, &self.desk.host),
            ))
            .child(kit::status(colors, id("state"), state, failed))
            .when(failed, |x| {
                x.child(
                    row()
                        .gap_2()
                        .child(button("again", "Try again").on_click(cx.listener(
                            move |this, _, _, cx| {
                                let desk = this.desk.clone();
                                desk.with(cx, |boards, now| boards.send_again(number, now));
                            },
                        )))
                        .child(button("drop", "Discard").on_click(cx.listener(
                            move |this, _, _, cx| {
                                let desk = this.desk.clone();
                                desk.with(cx, |boards, now| boards.give_up(number, now));
                            },
                        ))),
                )
            })
    }

    /// The field for a new comment, with whom it can name above it.
    fn write(&self, sheet: &Sheet, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let field = self.field(&Spot::Comment).map(|own| &own.field);
        let writes = field.is_some_and(|field| field.focus_handle(cx).is_focused(w));
        let naming = self.talk.naming.as_ref().filter(|_| writes);
        let choice = naming.map(Naming::spoken).unwrap_or_default();
        let offers = naming.filter(|naming| naming.is_open()).map(|naming| {
            let each = naming.found.iter().enumerate().map(|(at, offer)| {
                let id = self.desk.id(&format!("name.{at}"));
                let (name, kind) = (offer.name.clone(), offer.kind.clone());
                // Mouse only: whoever writes stays in the field, and its arrow keys choose.
                kit::choice(colors, id, name, kind, at == naming.chosen)
                    .on_click(cx.listener(move |this, _, w, cx| this.take_name(at, w, cx)))
            });
            kit::choices(colors, self.desk.id("names"), "Whom to name")
                .children(each.collect::<Vec<_>>())
        });
        let state = sheet.form(&Spot::Comment).map(|form| &form.state);
        // It would be odd to say of every comment that it isn't saved while someone writes it.
        let quiet = matches!(state, None | Some(FormState::Writing));
        let form = self.text(&Spot::Comment, "comment", "Comment", w, cx);
        div()
            .relative()
            .w_full()
            .children(form)
            .children(offers)
            .when(quiet, |x| {
                let id = self.desk.id("comment.hint");
                x.child(kit::note(colors, id, "Enter sends it. @ names someone."))
            })
            .child(kit::spoken(self.desk.id("naming"), choice))
    }

    /// A button for each of these links, because a link in a text has no focus. `of` says which text
    /// that is.
    pub(crate) fn opens(
        &self,
        part: &str,
        links: &[String],
        of: &str,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let colors = self.desk.colors(cx);
        let buttons = links.iter().enumerate().map(|(at, link)| {
            let id = self.desk.id(&format!("open.{part}.{at}"));
            let words = link.split_once("://").map_or(&**link, |(_, words)| words);
            let words: String = words.chars().take(40).collect();
            let (host, address) = (self.desk.host.clone(), link.clone());
            kit::button(colors, id, words, Kind::Quiet, true)
                .aria_label(format!("Open {link} from {of}"))
                .on_click(move |_, _, cx| host.open_external(&address, cx))
        });
        let buttons: Vec<_> = buttons.collect();
        (!buttons.is_empty()).then(|| row().flex_wrap().gap_2().children(buttons))
    }

    fn comment(&self, comment: &Comment, names: &Names, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let now = self.desk.now(cx);
        let name = self.desk.name(&comment.author, cx);
        let id = |part: &str| self.desk.id(&format!("comment.{part}.{}", comment.id));
        let at = moment(comment.at, now.server, &TimeZone::system());
        let edited = if comment.updated_at > comment.at {
            ", edited"
        } else {
            ""
        };
        let changes = self.desk.boards(cx).is_some_and(|boards| {
            let may = boards.may_card(&self.id, now, |rights, card| {
                rights.change_comment(comment, card)
            });
            may.is_ok()
        });
        let spot = Spot::EditComment(comment.id.clone());
        let editing = self.text(&spot, "comment", "Save", w, cx);
        let is_editing = editing.is_some();
        let gone = comment.id.clone();
        let button = |part: &str, words: &'static str| {
            kit::button(colors, id(part), words, Kind::Quiet, true)
                .aria_label(format!("{words} the comment of {name}"))
        };
        let body = match (&comment.body, editing) {
            (_, Some(form)) => form,
            (Some(body), None) => said(&id("text"), body, names, colors, &self.desk.host),
            (None, None) => kit::muted(colors, "This comment can’t be read."),
        };
        let readable = comment.body.is_some();
        // Its words are drawn in pieces, so the comment says them as a whole.
        let words = comment.body.as_deref();
        let words = words.map(|body| markup::plain(&markup::parse(body, names)));
        let words = words.unwrap_or_else(|| "This comment can’t be read.".to_owned());
        let spoken = format!("{name}, {at}{edited}. {words}");
        let blocks = comment.body.as_deref().filter(|_| !is_editing);
        let blocks = blocks.map(|body| markup::parse(body, names));
        let links = markup::links(&blocks.unwrap_or_default());
        let of = format!("the comment of {name}");
        let opens = self.opens(&format!("comment.{}", comment.id), &links, &of, cx);
        row()
            .w_full()
            .items_start()
            .gap_3()
            .child(kit::face(colors, &name, 8))
            .child(
                col()
                    .id(id("item"))
                    .accessibility_id(id("item"))
                    .role(Role::ListItem)
                    .aria_label(spoken)
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .child(small(colors, format!("{at}{edited}"))),
                    )
                    .child(body)
                    .children(opens)
                    .when(changes && !is_editing, |x| {
                        x.child(
                            row()
                                .gap_2()
                                .when(readable, |x| {
                                    x.child(button("edit", "Edit").on_click(cx.listener(
                                        move |this, _, _, cx| this.begin(spot.clone(), cx),
                                    )))
                                })
                                .child(button("delete", "Delete").on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        this.ask_to_delete(gone.clone(), w, cx);
                                    },
                                ))),
                        )
                    }),
            )
    }

    /// What happened lately. It is closed at first.
    pub(crate) fn activity(&self, cx: &Context<Self>) -> Option<Div> {
        let colors = self.desk.colors(cx);
        let sheet = self.sheet(cx)?;
        if sheet.activity().is_empty() {
            return None;
        }
        let now = self.desk.now(cx).server;
        let zone = TimeZone::system();
        let shown = sheet.activity().iter().filter(|_| self.history);
        let lines = shown.enumerate().map(|(nth, one)| {
            let name = self.desk.name(&one.actor, cx);
            let what = one.body.as_deref();
            let what = what.unwrap_or("did something that can’t be read");
            let at = moment(one.at, now, &zone);
            let id = self.desk.id(&format!("activity.{nth}"));
            kit::note(colors, id, format!("{name}: {what}, {at}"))
        });
        let lines: Vec<_> = lines.collect();
        let open = self.history;
        Some(
            col()
                .w_full()
                .gap_1()
                .child(
                    kit::fold(colors, self.desk.id("activity"), "Activity", open).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.history = !this.history;
                            cx.notify();
                        }),
                    ),
                )
                .children(lines),
        )
    }
}
