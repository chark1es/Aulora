//! One note in a tab: reading it, writing in it, and what others do to it meanwhile.

use std::rc::Rc;

use aulora_api::{Id, notes::ArchiveNote};
use aulora_client_chat::{
    document::Tick,
    merge::{carry_apart, follow},
    seen::Seen,
};
use aulora_client_notes::{Mark, Text, mark};
use aulora_notebook::{
    Act, Against, Age, Doing, Notebook, Now, Out, Page, Saving, Say, State, words,
};
use aulora_prose::{OnTick, Prose};
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    SharedString, Stateful, Subscription, WeakEntity, Window, div, prelude::*,
};

use crate::{compare::Compare, home, model::Model, moment, named, route_to};

/// The buttons above the text, with their names and keys.
const MARKS: [(Mark, &str, &str); 7] = [
    (Mark::Bold, "Bold", "B"),
    (Mark::Italic, "Italic", "I"),
    (Mark::Code, "Code", ""),
    (Mark::Heading, "Heading", ""),
    (Mark::List, "List", ""),
    (Mark::Ticks, "To-do list", ""),
    (Mark::Quote, "Quote", ""),
];

/// What is beside the note.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Details,
    History,
}

/// Where the keyboard goes with the next frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Enter {
    Title,
    Text,
    Side,
    Reading,
}

pub(crate) struct NoteView {
    pub host: Host,
    pub model: Entity<Model>,
    pub id: Id,
    pub prose: Prose,
    title: Field,
    body: Field,
    /// The version of the page that the fields have.
    shown: Option<u64>,
    /// The title and the text that the page and the fields both had last.
    had: (SharedString, SharedString),
    /// Counts what someone typed here.
    typed: u64,
    preview: bool,
    pub side: Option<Side>,
    /// The panel itself, for the keyboard.
    pub side_focus: FocusHandle,
    conflict: Compare,
    compare: Compare,
    /// What was asked of the server last, and why it didn't work.
    act: Option<u64>,
    problem: Option<String>,
    named: SharedString,
    enters: Option<Enter>,
    /// What someone wrote here is becoming a note of its own.
    moving: bool,
    /// The next frame goes to this note, or to the library.
    goes: Option<Option<Id>>,
    _follows: [Subscription; 5],
}

/// A part of the note once a word is done that somebody has composed: what it goes over, and what it
/// says. It `had` a text, and is `mine` now. Somebody else can have made `there` of it meanwhile. If
/// both are about the same place, nobody guesses, and it goes over what it had.
fn finished(had: &str, mine: &str, there: &str) -> (String, String) {
    match carry_apart(had, mine, there) {
        Some(both) => (there.to_owned(), both),
        None => (had.to_owned(), mine.to_owned()),
    }
}

impl NoteView {
    pub fn new(host: Host, model: Entity<Model>, id: Id, cx: &mut Context<Self>) -> Self {
        let own = |name: &str| host.control_id(&format!("note.{name}"));
        let title = Field::line(own("field.title"), "Title", cx);
        let body = Field::editor(own("field.text"), "Text, with Markdown", cx);
        let prose = Prose::new(own("text"), "Text of the note", cx);
        let conflict = Compare::new(own("conflict"), "What their version changes", cx);
        let compare = Compare::new(own("compared"), "What differs", cx);
        let closing = model.clone();
        let follows = [
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe(&model, |this, _, say: &Say, cx| this.hear(say, cx)),
            title.observe(cx, Self::field_changed),
            body.observe(cx, Self::field_changed),
            cx.on_release(move |this, cx| {
                let note = this.id.clone();
                let looks = this.side == Some(Side::History);
                closing.update(cx, |model, cx| {
                    if looks {
                        model.with(cx, |book, now| book.look_away(&note, now));
                    }
                    model.with(cx, |book, now| book.close(&note, now));
                });
            }),
        ];
        let mut this = Self {
            host,
            model,
            id,
            prose,
            title,
            body,
            shown: None,
            had: Default::default(),
            typed: 0,
            preview: false,
            side: None,
            side_focus: cx.focus_handle(),
            conflict,
            compare,
            act: None,
            problem: None,
            named: SharedString::default(),
            enters: None,
            moving: false,
            goes: None,
            _follows: follows,
        };
        this.with(cx, |book, note, now| book.open(note, now));
        this.sync(cx);
        this
    }

    pub fn book<'a>(&self, cx: &'a App) -> Option<&'a Notebook> {
        self.model.read(cx).book()
    }

    pub fn page<'a>(&self, cx: &'a App) -> Option<&'a Page> {
        self.book(cx)?.page(&self.id)
    }

    pub fn now(&self, cx: &App) -> Now {
        self.model.read(cx).now(cx)
    }

    /// Lets this note do something.
    pub fn with(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Notebook, &Id, Now) -> Out,
    ) {
        let note = &self.id;
        self.model.update(cx, |model, cx| {
            model.with(cx, |book, now| call(book, note, now));
        });
    }

    /// The same for something that the server has to do. If it doesn't, the reason shows here.
    pub fn act(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Notebook, &Id, Now) -> (u64, Out),
    ) {
        self.problem = None;
        let note = &self.id;
        self.act = self.model.update(cx, |model, cx| {
            model.act(cx, |book, now| call(book, note, now))
        });
        cx.notify();
    }

    /// Not zero while something here is nowhere else, and another number after each change.
    pub fn at_risk(&self, cx: &App) -> u64 {
        let page = self.page(cx);
        let lost = page.is_some_and(|page| page.is_unsaved() && page.is_refused_here());
        if lost { self.typed.max(1) } else { 0 }
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        match say {
            Say::Note(note) if *note == self.id => self.sync(cx),
            // Its folder or a name of a tag can be another one.
            Say::Library => {}
            Say::Restored(note) if *note == self.id => {
                self.close_side(cx);
                self.host
                    .announce("This version is the note’s text again", cx);
            }
            Say::Tell { note, why } if *note == self.id => self.problem = Some(why.clone()),
            Say::Acted { act, result } if self.act == Some(*act) => {
                self.act = None;
                self.problem = result.as_ref().err().cloned();
            }
            // It came of what someone wrote here, if that is gone now.
            Say::Created(note) => {
                let written = self.page(cx).is_some_and(Page::is_unsaved);
                if std::mem::take(&mut self.moving) && !written {
                    self.goes = Some(Some(note.clone()));
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Takes over what the page has now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let model = self.model.clone();
        let Some(page) = model.read(cx).book().and_then(|book| book.page(&self.id)) else {
            // Access has ended. Nothing may stay in the fields.
            self.prose.set("");
            self.shown = None;
            self.had = Default::default();
            self.title.set_value("", cx);
            self.body.set_value("", cx);
            return self.name_tab("Note".into(), cx);
        };
        let version = page.version();
        let composing = self.is_composing(cx);
        let is_new = self.shown != Some(version) && !composing;
        if is_new && self.shown.is_some() && page.is_writing() && self.fields(cx) != self.had {
            // Somebody has just finished a word, and it isn't in the page yet.
            return self.field_changed(cx);
        }
        let title = page.title().to_owned();
        let there = page.note().is_some();
        // While someone types, nobody sees it, and reading a long text takes time.
        if !page.is_writing() || self.preview || page.is_gone() {
            self.prose.set(page.body());
        }
        let body = is_new.then(|| page.body().to_owned());
        let conflict = page.conflict();
        let people = page.note().map(|note| note.summary.last_editor.clone());
        let history = page.history();
        let actors = history.and_then(|history| history.entries());
        let actors = actors
            .into_iter()
            .flatten()
            .map(|entry| entry.actor.clone());
        let people: Vec<Id> = people.into_iter().chain(actors).collect();
        let compared = history.and_then(|history| history.compared()).cloned();
        self.conflict.set(conflict.as_ref());
        self.compare.set(compared.as_ref());
        if let Some(body) = body {
            self.shown = Some(version);
            self.had = (title.clone().into(), body.clone().into());
            let old = self.body.value(cx);
            let chosen = self.body.selection(cx).unwrap_or_default();
            let chosen = follow(&old, &body, chosen);
            self.body.set_value_at(body, chosen, cx);
            let old = self.title.value(cx);
            let chosen = self.title.selection(cx).unwrap_or_default();
            let chosen = follow(&old, &title, chosen);
            self.title.set_value_at(title.clone(), chosen, cx);
        }
        self.model.update(cx, |model, cx| model.meet(people, cx));
        let title = if there || !title.is_empty() {
            named(&title, "note")
        } else {
            "Note".into()
        };
        self.name_tab(title.into(), cx);
    }

    fn name_tab(&mut self, title: SharedString, cx: &mut Context<Self>) {
        if title != self.named {
            self.named = title.clone();
            let host = self.host.clone();
            // The shell can be what is changing.
            cx.defer(move |cx| host.set_title(title, cx));
        }
    }

    /// Whether an input method is composing a word in one of the fields.
    fn is_composing(&self, cx: &App) -> bool {
        self.title.is_composing(cx) || self.body.is_composing(cx)
    }

    /// The title and the text, as they stand there.
    fn fields(&self, cx: &App) -> (SharedString, SharedString) {
        (self.title.value(cx), self.body.value(cx))
    }

    /// Someone typed, or only the caret moved. A word that they are still choosing stays here,
    /// because the page would save it for everybody.
    fn field_changed(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.page(cx).filter(|page| page.is_writing()) else {
            return;
        };
        if self.is_composing(cx) {
            return;
        }
        let is_behind = self.shown != Some(page.version());
        let (title, body) = self.fields(cx);
        let changed = |had: &str, mine: &str, there: &str| {
            if is_behind {
                finished(had, mine, there)
            } else {
                (there.to_owned(), mine.to_owned())
            }
        };
        let titles = changed(&self.had.0, &title, page.title());
        let bodies = changed(&self.had.1, &body, page.body());
        let is_apart = titles.0 != page.title() || bodies.0 != page.body();
        let titled = (titles.1 != page.title()).then(|| titles.1.clone());
        let worded = (bodies.1 != page.body()).then(|| bodies.1.clone());
        self.had = (title, body);
        if is_apart {
            // Somebody else has written over the same place since, so nobody guesses.
            self.typed += 1;
            let (title, body) = (titles.0, bodies.0);
            let base = Text { title, body };
            let (title, body) = (titles.1, bodies.1);
            let text = Text { title, body };
            self.with(cx, |book, note, now| {
                book.typed_apart(note, base, text, now)
            });
            return self.sync(cx);
        }
        if titled.is_none() && worded.is_none() {
            if is_behind {
                self.sync(cx);
            }
            return;
        }
        self.typed += 1;
        if let Some(title) = titled {
            self.with(cx, |book, note, now| book.typed_title(note, title, now));
        }
        if let Some(body) = worded {
            self.with(cx, |book, note, now| book.typed_body(note, body, now));
        }
        let page = self.page(cx);
        let is_same = |page: &&Page| *page.title() == *self.had.0 && *page.body() == *self.had.1;
        if page.filter(is_same).is_some() {
            // These fields have it already. Those of other views take it over.
            self.shown = page.map(Page::version);
        } else {
            self.sync(cx);
        }
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        self.preview = false;
        self.problem = None;
        self.with(cx, |book, note, now| book.begin_writing(note, now));
        self.enters = Some(Enter::Text);
    }

    fn end(&mut self, cx: &mut Context<Self>) {
        self.with(cx, |book, note, now| book.end_writing(note, now));
        self.enters = Some(Enter::Reading);
    }

    fn mark(&mut self, sign: Mark, w: &mut Window, cx: &mut Context<Self>) {
        // Not in the middle of a composition.
        let Some(chosen) = self.body.selection(cx) else {
            return;
        };
        let text = self.body.value(cx);
        let edit = mark(&text, chosen.start, chosen.end, sign);
        let (from, to) = edit.select;
        self.body
            .replace_and_select(edit.start..edit.end, &edit.with, from..to, w, cx);
        w.focus(&self.body.focus_handle(cx), cx);
    }

    /// Puts what someone wrote into a note of its own.
    fn move_out(&mut self, cx: &mut Context<Self>) {
        self.moving = true;
        self.with(cx, |book, note, now| book.as_new(note, now));
    }

    fn copy(&self, cx: &mut App) {
        if let Some(page) = self.page(cx) {
            let text = format!("{}\n\n{}", page.title(), page.body());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.host.announce("Copied", cx);
        }
    }

    pub fn open_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.turn_side(Some(side), cx);
        self.enters = Some(Enter::Side);
        cx.notify();
    }

    /// Its history goes with it, and so does the version that shows in the place of the text.
    pub fn close_side(&mut self, cx: &mut Context<Self>) {
        if self.turn_side(None, cx).is_some() {
            self.enters = Some(Enter::Reading);
        }
    }

    /// Other windows can show the history of this note too. So this view says only for itself
    /// whether it needs it. Returns what stood there.
    fn turn_side(&mut self, side: Option<Side>, cx: &mut Context<Self>) -> Option<Side> {
        let old = std::mem::replace(&mut self.side, side);
        let looks = |side| side == Some(Side::History);
        match (looks(old), looks(side)) {
            (false, true) => self.with(cx, |book, note, now| book.look_back(note, now)),
            (true, false) => self.with(cx, |book, note, now| book.look_away(note, now)),
            _ => {}
        }
        old
    }

    /// Asks first, and then does it with what was `seen` at the question. See [`kit::ask`].
    pub fn ask<T: 'static>(
        &self,
        words: (&str, &str, &str),
        seen: T,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let this = cx.weak_entity();
        kit::ask(words, seen, w, cx, move |seen, cx| {
            let _ = this.update(cx, |this, cx| then(this, seen, cx));
        });
    }

    /// The same about the text in the fields, and what it can be exchanged for. Nothing happens if
    /// either is another one by the time of the yes.
    fn ask_about_text(
        &self,
        words: (&str, &str, &str),
        w: &mut Window,
        cx: &mut Context<Self>,
        does: fn(&mut Notebook, &Id, Seen, Now) -> Out,
    ) {
        let Some(seen) = self.page(cx).map(Page::seen) else {
            return;
        };
        self.ask(words, seen, w, cx, move |this, seen, cx| {
            this.problem = None;
            this.with(cx, |book, note, now| does(book, note, seen, now));
            this.enters = Some(Enter::Text);
        });
    }

    pub fn control(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("note.{name}"))
    }

    pub fn button(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        kit::button(colors, self.control(name), words, kind, true)
            .on_click(cx.listener(move |this, _, w, cx| does(this, w, cx)))
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let writing = self.page(cx).is_some_and(Page::is_writing) && !self.preview;
        let only_secondary = stroke.modifiers.secondary(cx)
            && !(stroke.modifiers.shift || stroke.modifiers.alt)
            && stroke.modifiers.number_of_modifiers() == 1;
        match stroke.key.as_str() {
            "escape" if !stroke.modifiers.modified() && self.side.is_some() => {
                self.close_side(cx);
            }
            "s" if only_secondary => {
                self.with(cx, |book, note, now| book.save(note, now));
            }
            "b" if only_secondary && writing => self.mark(Mark::Bold, w, cx),
            "i" if only_secondary && writing => self.mark(Mark::Italic, w, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // What it looks like.

    /// The folder, who changed it last and when.
    fn about(&self, book: &Notebook, cx: &App) -> Option<String> {
        let page = book.page(&self.id)?;
        let summary = book.summary(&self.id);
        let note = summary.or(page.note().map(|note| &note.summary))?;
        let shelves = book.shelves();
        let folder = note.folder.as_ref();
        let folder = folder.and_then(|id| shelves?.folder(id));
        let folder = folder.map_or("Without a folder".into(), |own| named(&own.name, "folder"));
        let editor = self.model.read(cx).called(&note.last_editor, cx);
        let time = moment(note.updated_at);
        let archived = if note.archived { "Archived · " } else { "" };
        Some(format!(
            "{archived}{folder} · Last changed by {editor}, {time}"
        ))
    }

    fn notices(&self, book: &Notebook, page: &Page, cx: &App) -> Vec<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let mut all = vec![];
        let mut say = |key: &str, words: String, problem: bool| {
            all.push(kit::status(colors, self.control(key), words, problem));
        };
        let saving = book.saving(&self.id, self.now(cx));
        if let Some(words) = words::saving(&saving) {
            let calm = matches!(
                saving,
                Saving::Saved | Saving::Waiting | Saving::Sending | Saving::Offline
            );
            say("saving", words, !calm);
        }
        if book.is_behind(&self.id) {
            let words = "Somebody has changed this note since. The new version isn’t here yet.";
            say("behind", words.into(), false);
        } else if let Age::Since(at) = book.age() {
            say(
                "age",
                format!("This note is as it was on {}.", moment(at)),
                false,
            );
        }
        let damaged = page.note().is_some_and(|note| note.summary.damaged);
        if damaged {
            say("damaged", words::DAMAGED.into(), true);
        }
        if let Some(why) = page.problem() {
            say("load", why.to_owned(), true);
        }
        if let Some(why) = &self.problem {
            say("problem", why.clone(), true);
        }
        all
    }

    fn head(&self, book: &Notebook, page: &Page, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let writing = page.is_writing();
        let there = page.note().is_some_and(|note| !note.summary.damaged) && !page.is_gone();
        let edits = book.may(Doing::Edit, self.now(cx)).is_ok();
        let quiet = Kind::Quiet;
        let back = self.button("back", "All notes", quiet, cx, |this, _, cx| {
            this.goes = Some(None);
            cx.notify();
        });
        let title = if writing {
            div().child(self.title.show_bare(colors, w, cx))
        } else {
            div().child(kit::title(self.control("title"), self.named.clone()))
        };
        let mut buttons = vec![];
        if writing {
            let words = if self.preview { "Write" } else { "Preview" };
            buttons.push(
                self.button("preview", words, Kind::Other, cx, |this, _, cx| {
                    this.preview = !this.preview;
                    let next = if this.preview {
                        Enter::Reading
                    } else {
                        Enter::Text
                    };
                    this.enters = Some(next);
                    this.sync(cx);
                    cx.notify();
                }),
            );
            buttons.push(self.button("done", "Done", Kind::Main, cx, |this, _, cx| {
                this.end(cx);
            }));
        } else if there && edits {
            buttons.push(self.button("edit", "Edit", Kind::Main, cx, |this, _, cx| {
                this.begin(cx);
            }));
        }
        if page.note().is_some() {
            for (side, key, words) in [
                (Side::Details, "details", "Details"),
                (Side::History, "history", "History"),
            ] {
                let open = self.side == Some(side);
                let button = self.button(key, words, Kind::Other, cx, move |this, _, cx| {
                    if this.side == Some(side) {
                        this.close_side(cx);
                        cx.notify();
                    } else {
                        this.open_side(side, cx);
                    }
                });
                buttons.push(button.aria_expanded(open));
            }
        }
        let about = self.about(book, cx);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .w_full()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(back)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(title.flex_1().min_w(kit::space(40)))
                    .children(buttons),
            )
            .children(about.map(|about| kit::note(colors, self.control("about"), about)))
            .children(self.notices(book, page, cx))
    }

    /// Somebody changed the same part, or an earlier start left another text. Nothing is lost before
    /// someone has chosen.
    fn choice(&self, is_earlier: bool, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let words = if is_earlier {
            "You wrote another text here before, and Aulora could only read it now. This is what \
             would change here with the earlier one:"
        } else {
            "Someone else has changed this meanwhile. This is what would change here with their \
             version:"
        };
        // No line of the comparison says it, and it can be all that differs.
        let titles = self.conflict.title().map(|(mine, other)| {
            let whose = if is_earlier {
                "in the earlier one"
            } else {
                "in their version"
            };
            let words = format!("Title: “{mine}” here, “{other}” {whose}");
            kit::paragraph(self.control("conflict.name"), words)
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .py_3()
            .bg(kit::color(colors.surface_1))
            .child(
                div()
                    .px_6()
                    .child(kit::paragraph(self.control("conflict.about"), words))
                    .children(titles),
            )
            .when(!self.conflict.is_empty(), |x| {
                x.child(
                    div()
                        .h(kit::space(48))
                        .w_full()
                        .child(self.conflict.show(&self.host, cx)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .px_6()
                    .children(if is_earlier {
                        self.earlier_or_this(cx)
                    } else {
                        self.mine_or_theirs(cx)
                    })
                    .child(self.button(
                        "both",
                        if is_earlier {
                            "Make a new note of this one"
                        } else {
                            "Make a new note of mine"
                        },
                        Kind::Other,
                        cx,
                        |this, _, cx| this.move_out(cx),
                    )),
            )
            .into_any_element()
    }

    /// The two ways out if somebody else has saved another text.
    fn mine_or_theirs(&self, cx: &Context<Self>) -> [Stateful<Div>; 2] {
        let mine = self.button("mine", "Keep mine", Kind::Main, cx, |this, _, cx| {
            this.with(cx, |book, note, now| book.keep_mine(note, now));
            this.enters = Some(Enter::Text);
        });
        let theirs = self.button("theirs", "Take theirs", Kind::Other, cx, |this, w, cx| {
            let ask = (
                "Take their version?",
                "What you wrote here since the last save is lost.",
                "Take theirs",
            );
            this.ask_about_text(ask, w, cx, Notebook::take_theirs);
        });
        let keep = "Theirs stays in the history of the note.";
        [mine.aria_description(keep), theirs]
    }

    /// The same for a text of their own that an earlier start left.
    fn earlier_or_this(&self, cx: &Context<Self>) -> [Stateful<Div>; 2] {
        let this = self.button("mine", "Keep this one", Kind::Main, cx, |this, w, cx| {
            let ask = (
                "Keep what is written here?",
                "The text that you wrote before is lost.",
                "Keep this one",
            );
            this.ask_about_text(ask, w, cx, Notebook::keep_this);
        });
        let words = "Take the earlier one";
        let earlier = self.button("theirs", words, Kind::Other, cx, |this, w, cx| {
            let ask = (
                "Take the earlier text?",
                "What is written here now is lost.",
                "Take the earlier one",
            );
            this.ask_about_text(ask, w, cx, Notebook::take_earlier);
        });
        [this, earlier]
    }

    /// Somebody deleted it while someone was writing here.
    fn left_over(&self, page: &Page, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let words = if page.is_unsaved() {
            "Someone has deleted this note. This is what you wrote, and it wasn’t saved."
        } else {
            "This note doesn’t exist any more."
        };
        let own = page.is_unsaved().then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(self.button(
                    "again",
                    "Make a new note of it",
                    Kind::Main,
                    cx,
                    |this, _, cx| this.move_out(cx),
                ))
                .child(
                    self.button("copy", "Copy it", Kind::Other, cx, |this, _, cx| {
                        this.copy(cx);
                    }),
                )
                .child(
                    self.button("discard", "Discard it", Kind::Other, cx, |this, w, cx| {
                        let ask = (
                            "Discard what you wrote?",
                            "Nothing brings it back.",
                            "Discard",
                        );
                        this.ask_about_text(ask, w, cx, Notebook::discard);
                    }),
                )
        });
        let text = page.is_unsaved().then(|| {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(self.prose.show(&self.host, None, cx))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_6()
                    .child(kit::status(colors, self.control("gone"), words, true))
                    .children(own),
            )
            .children(text)
            .into_any_element()
    }

    fn tools(&self, cx: &Context<Self>) -> Div {
        let mac = cfg!(target_os = "macos");
        let buttons = MARKS.map(|(sign, words, key)| {
            let name = format!("mark.{}", words.to_lowercase().replace(' ', "-"));
            let button = self.button(&name, words, Kind::Quiet, cx, move |this, w, cx| {
                this.mark(sign, w, cx);
            });
            let keys = if mac { "Command+" } else { "Control+" };
            button.when(!key.is_empty(), |x| {
                x.aria_keyshortcuts(format!("{keys}{key}"))
            })
        });
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap_1()
            .px_6()
            .pt_2()
            .children(buttons)
    }

    /// The field, with as many lines as there is room for.
    fn editor(
        &self,
        colors: &'static Palette,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let line = kit::space(11) * 0.5;
        let room = w.viewport_size().height - kit::space(100);
        let rows = (room / line).floor().max(6.) as usize;
        self.body.set_rows(rows, cx);
        div()
            .id(self.control("editor"))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px_6()
            .py_2()
            .child(self.body.show_bare(colors, w, cx))
    }

    fn reading(&self, book: &Notebook, page: &Page, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        if page.note().is_none() {
            let words = if book.is_online() || page.is_recalling() {
                "Loading…"
            } else {
                "This note isn’t on this computer. It opens once you’re connected."
            };
            return div()
                .track_focus(self.prose.focus_handle())
                .p_6()
                .child(kit::status(colors, self.control("loading"), words, false))
                .into_any_element();
        }
        if self.prose.is_empty() {
            return div()
                .track_focus(self.prose.focus_handle())
                .p_6()
                .child(kit::note(
                    colors,
                    self.control("empty"),
                    "This note is empty.",
                ))
                .into_any_element();
        }
        let this: WeakEntity<Self> = cx.weak_entity();
        let tick: OnTick = Rc::new(move |tick: Tick, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.problem = None;
                this.with(cx, |book, note, now| book.tick_box(note, tick, now));
            });
        });
        let edits = book.may(Doing::Edit, self.now(cx)).is_ok() && !page.is_gone();
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.prose.show(&self.host, edits.then_some(tick), cx))
            .into_any_element()
    }

    /// A version from the history, in the place of the text.
    fn earlier(&self, page: &Page, cx: &Context<Self>) -> Option<AnyElement> {
        // Another window can look at one too.
        let history = page
            .history()
            .filter(|_| self.side == Some(Side::History))?;
        let (number, against) = history.picked()?;
        let colors = self.host.colors(cx);
        let compared = history.compared();
        let same = compared.is_some_and(|compared| compared.is_same());
        let title = compared.and_then(|compared| compared.title.as_ref());
        let title = title.map(|(old, new)| format!("Title: “{old}” became “{new}”"));
        let words = match against {
            Against::Before => "What this change did",
            Against::Now => "From this version to the note as it is now",
        };
        let (other, turn) = match against {
            Against::Before => (Against::Now, "Compare with now"),
            Against::Now => (Against::Before, "Compare with the one before"),
        };
        let state = match (history.problem(), compared, same) {
            (Some(why), ..) => Some((why.to_owned(), true)),
            (None, None, _) => Some(("Loading…".into(), false)),
            (None, Some(_), true) => Some(("Nothing differs.".into(), false)),
            (None, Some(compared), false) if compared.rows.is_empty() && title.is_none() => {
                Some(("Only its folder or its tags differ.".into(), false))
            }
            _ => None,
        };
        let may = self.book(cx)?.may(Doing::Edit, self.now(cx)).is_ok();
        let restore = (may && history.version(number).is_some()).then(|| {
            self.button(
                "restore",
                "Bring this version back",
                Kind::Main,
                cx,
                move |this, w, cx| {
                    let page = this.page(cx);
                    let note = page.and_then(Page::note);
                    let Some(seen) = note.map(|note| note.summary.revision) else {
                        return;
                    };
                    // Another window can look at another version, or at none, before the answer.
                    let version = page.and_then(Page::history);
                    let version = version.and_then(|history| history.version(number));
                    let ask = (
                        "Bring this version back?",
                        "The note gets this title and text again. What it has now stays in the \
                         history.",
                        "Bring it back",
                    );
                    this.ask(ask, (version, seen), w, cx, |this, (version, seen), cx| {
                        this.act(cx, |book, note, now| book.restore(note, version, seen, now));
                    });
                },
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_6()
                        .py_3()
                        .child(kit::section(self.control("compared.title"), words))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(self.button(
                                    "turn",
                                    turn,
                                    Kind::Other,
                                    cx,
                                    move |this, _, cx| {
                                        this.with(cx, |book, note, now| {
                                            book.compare(note, number, other, now)
                                        });
                                    },
                                ))
                                .children(restore),
                        )
                        .children(
                            title.map(|title| kit::paragraph(self.control("compared.name"), title)),
                        )
                        .children(state.map(|(words, problem)| {
                            kit::status(colors, self.control("compared.state"), words, problem)
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.compare.show(&self.host, cx)),
                )
                .into_any_element(),
        )
    }

    fn enter(&mut self, to: Enter, w: &mut Window, cx: &mut Context<Self>) {
        let writing = self.page(cx).is_some_and(Page::is_writing) && !self.preview;
        let focus = match to {
            Enter::Side => self.side_focus.clone(),
            Enter::Title if writing => self.title.focus_handle(cx),
            Enter::Text | Enter::Reading if writing => self.body.focus_handle(cx),
            Enter::Title | Enter::Text | Enter::Reading => self.prose.focus_handle().clone(),
        };
        w.focus(&focus, cx);
    }

    /// Whether the title has the keyboard. The text gets it by itself.
    pub fn is_title(&self, focus: &FocusHandle, cx: &App) -> bool {
        self.title.focus_handle(cx) == *focus
    }

    pub fn enter_title(&mut self, cx: &mut Context<Self>) {
        self.enters = Some(Enter::Title);
        cx.notify();
    }

    /// For the buttons of the panel at the side.
    pub fn archive(&mut self, archived: bool, cx: &mut Context<Self>) {
        self.act(cx, |book, note, now| {
            let note = note.clone();
            book.act(Act::from(ArchiveNote { note, archived }), now)
        });
    }
}

impl Focusable for NoteView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let writing = self.page(cx).is_some_and(Page::is_writing) && !self.preview;
        if writing {
            self.body.focus_handle(cx)
        } else {
            self.prose.focus_handle().clone()
        }
    }
}

impl Render for NoteView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(to) = self.goes.take() {
            let route = to.as_ref().map_or_else(home, route_to);
            if let Some(route) = route {
                self.host.open(&route, Place::Here, w, cx);
            }
        }
        if let Some(to) = self.enters.take() {
            self.enter(to, w, cx);
        }
        let colors = self.host.colors(cx);
        let writing = self.page(cx).is_some_and(Page::is_writing) && !self.preview;
        let editor = writing.then(|| self.editor(colors, w, cx).into_any_element());
        let whole = div()
            .id(self.control("note"))
            .flex()
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key));
        let book = self.book(cx);
        let book = book.filter(|book| book.state() != State::Hidden);
        let Some((book, page)) = book.and_then(|book| Some((book, book.page(&self.id)?))) else {
            // The same as for a note that doesn't exist.
            let words = "This note doesn’t exist, or you can’t open it any more.";
            return whole.child(
                kit::page(self.control("hidden"), "Note")
                    .track_focus(self.prose.focus_handle())
                    .child(kit::column().child(kit::paragraph(self.control("hidden.why"), words))),
            );
        };
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.head(book, page, w, cx));
        let main = if page.is_gone() {
            main.child(self.left_over(page, cx))
        } else if let Some(earlier) = self.earlier(page, cx) {
            main.child(earlier)
        } else {
            let choice = page
                .is_contested()
                .then(|| self.choice(page.has_earlier(), cx));
            let main = main.children(choice);
            match editor {
                Some(editor) => main.child(self.tools(cx)).child(editor),
                None => main.child(self.reading(book, page, cx)),
            }
        };
        let side = self.side.map(|side| self.side(side, book, page, cx));
        whole.child(main).children(side)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_over_the_same_place_is_never_put_together_with_theirs() {
        for (had, mine, there) in [
            // Put behind each other, these are the same in both orders.
            ("Room 一", "Room 二", "Room 二二"),
            ("Room ", "Room 二", "Room 二二"),
            ("10 kg", "11 kg", "111 kg"),
            ("maps", "ロープmaps", "boots, maps"),
        ] {
            // It is a question then: see `Notebook::typed_apart`.
            let (base, text) = finished(had, mine, there);
            assert_ne!(base, there, "{mine} and {there}");
            assert_eq!((base.as_str(), text.as_str()), (had, mine));
        }
        // Elsewhere in the line both stay.
        let (base, text) = finished("maps", "ロープmaps", "maps and water");
        assert_eq!(base, "maps and water");
        assert_eq!(text, "ロープmaps and water");
        let (base, text) = finished("maps", "maps", "boots");
        assert_eq!((base.as_str(), text.as_str()), ("boots", "boots"));
    }
}
