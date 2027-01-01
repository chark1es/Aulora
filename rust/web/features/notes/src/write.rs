//! Writing in a note. It saves itself a moment after typing stops. What isn't
//! saved is a draft in this browser, also after the page was closed.
use crate::{
    actions::note_title,
    note::Page,
    shelf::{TOO_BUSY, TRIES},
};
use aulora_api::{
    Code,
    notes::{MAX_BODY, Note, UpdateNote},
};
use aulora_client_chat::{
    document::{Tick, found_again, ticked},
    text::{from_utf16, to_utf16},
};
use aulora_client_notes::{
    Editing, Kind, Mark, Next, Part, Text,
    edit::{COMPOSING_MS, PAUSE_MS, applied, draft_slot},
    folded, lines, mark,
};
use aulora_web_shell::{Draft, Storage, pause};
use aulora_web_ui::{Icon, Show, TextField, composes, focus_when_drawn, fresh_id, icon, icons};
use aulora_web_workspace::document;
use leptos::{
    ev::{self, KeyboardEvent},
    html::Textarea,
    prelude::*,
    task::spawn_local,
};
use std::time::Duration;
use wasm_bindgen::JsCast;
use web_sys::{HtmlDocument, HtmlTextAreaElement};

#[derive(Clone, Debug, PartialEq)]
enum State {
    /// The server has everything that was typed.
    Saved,
    /// Something was typed, or is on its way.
    Waiting,
    Unnamed,
    /// In the server's words.
    Refused(String),
}

#[derive(Clone, Copy)]
pub struct Writer {
    page: Page,
    draft: Draft,
    editing: RwSignal<Option<Editing>>,
    state: RwSignal<State>,
    /// One save at a time.
    saving: StoredValue<bool>,
    /// Grows with each change, so that only the last one's pause counts.
    typed: StoredValue<u32>,
    /// The keyboard is in the middle of a word, as with Japanese and Chinese. That stays in this
    /// browser until the word is done.
    composing: StoredValue<bool>,
    node: NodeRef<Textarea>,
    /// The field gets the focus when it is drawn next.
    focused: StoredValue<bool>,
    /// What this person wrote when nobody may see the notes any more, if no store gave it back.
    lost: RwSignal<Option<String>>,
}

impl Writer {
    pub fn new(page: Page, visible: Signal<bool>) -> Self {
        let shell = page.shelf.shell;
        let slot = page.id.with_value(draft_slot);
        // Whoever may not see the notes any more gets their own lines back, and not the note.
        let place = Signal::derive(move || {
            page.note.with(|note| {
                let title = note_title(&note.as_ref()?.summary);
                Some(format!("“{title}” in the notes"))
            })
        });
        let draft = Draft::new(shell, "notes".into(), slot).named(place, Some("words"));
        let node = NodeRef::new();
        let writer = Self {
            page,
            draft,
            state: RwSignal::new(State::Saved),
            editing: RwSignal::new(None),
            saving: StoredValue::new(false),
            typed: StoredValue::new(0),
            composing: StoredValue::new(false),
            node,
            focused: focus_when_drawn(node),
            lost: RwSignal::new(None),
        };
        draft.keeps(
            move || {
                let kept = |own: &Option<Editing>| own.as_ref().map(Editing::stored_with_words);
                writer.editing.with(kept).unwrap_or_default()
            },
            move |left| writer.found(left),
        );
        // Once a closed store has been read, a change typed meanwhile can leave if nothing earlier
        // stood in its way.
        Effect::new(move |_| {
            if !draft.is_unread()
                && writer.state.get_untracked() == State::Waiting
                && !writer.composing.get_value()
            {
                writer.save();
            }
        });
        // What others wrote where nobody typed here shows up at once. A draft
        // from an earlier visit goes on being saved.
        Effect::new(move |_| {
            page.note.with(|note| {
                if let Some(note) = note {
                    writer.follow(note);
                }
            });
        });
        // The shell has given back what was stored, right when it heard of this, unless the draft
        // was too long for its words. What is still here would leave by itself if the right came
        // back.
        Effect::new(move |_| {
            if !page.shelf.closed.get() || !untrack(|| writer.is_open()) {
                return;
            }
            let own = writer
                .editing
                .with_untracked(|own| own.as_ref().map(Editing::own_words));
            let is_back =
                draft.is_kept() && draft.text.with_untracked(|text| Editing::has_words(text));
            let own = own.filter(|own| !own.is_empty() && !is_back);
            writer.close();
            writer.lost.set(own);
        });
        // Leaving the note doesn't wait for the pause.
        Effect::new(move |_| {
            if !visible.get() {
                writer.composing.set_value(false);
                writer.save();
            }
        });
        let storage = shell.storage();
        shell.protect(Signal::derive(move || {
            let changed = writer
                .editing
                .with(|own| own.as_ref().is_some_and(Editing::is_changed));
            changed && storage.get() != Storage::Ready || writer.has_lost()
        }));
        writer
    }

    /// This is the note now, or it was one already when a draft came.
    fn follow(self, note: &Note) {
        let before = self.editing.get_untracked();
        let mut next = before.clone();
        if let Some(own) = &mut next {
            own.follow(note);
        }
        // What it goes over can be another text, too.
        if next != before {
            self.editing.set(next);
        }
        if self.state.get_untracked() == State::Waiting && !self.composing.get_value() {
            self.save();
        }
    }

    /// An earlier visit left this, and this browser may have said it only now. If something else
    /// is written here already, the person chooses.
    fn found(self, left: &str) {
        let Some(left) = Editing::restored(left) else {
            return;
        };
        let own = self.editing.get_untracked().filter(Editing::is_changed);
        self.editing.set(Some(match own {
            None => left,
            Some(mut own) => {
                own.finds(left);
                own
            }
        }));
        self.state.set(State::Waiting);
        if let Some(note) = self.page.note.get_untracked() {
            self.follow(&note);
        }
    }

    /// Whether someone writes here.
    pub fn is_open(&self) -> bool {
        self.editing.with(Option::is_some)
    }

    pub fn begin(self) {
        let own = self
            .page
            .note
            .with_untracked(|note| note.as_ref().map(Editing::new));
        if own.is_none() {
            return;
        }
        self.state.set(State::Saved);
        self.focused.set_value(true);
        self.editing.set(own);
    }

    /// Ticks a box in the text without opening it. One goes after the other,
    /// over whatever the text is by then.
    pub fn tick(self, tick: Tick) {
        let body = |note: &Option<Note>| note.as_ref().map(|note| note.body.clone());
        let Some(seen) = self.page.note.with_untracked(body) else {
            return;
        };
        spawn_local(async move {
            if !self.wait_for_turn().await {
                return;
            }
            let done = self.send_tick(&seen, tick).await;
            self.saving.try_set_value(false);
            if let Err(why) = done {
                self.page.shelf.shell.tell(why);
                // The browser has ticked the box already.
                self.page.redraw.try_update(|n| *n = n.wrapping_add(1));
            }
        });
    }

    /// Until no save is on its way. Then the next one is this caller's, who sets `saving` back.
    /// False if the view is gone.
    async fn wait_for_turn(&self) -> bool {
        while self.saving.try_get_value() == Some(true) {
            pause(Duration::from_millis(50)).await;
        }
        self.saving.try_set_value(true).is_none()
    }

    /// `seen` is the text that they saw. In another one, the same place can be another task.
    async fn send_tick(&self, seen: &str, tick: Tick) -> Result<(), String> {
        for _ in 0..TRIES {
            let now = self.page.note.try_get_untracked().flatten();
            let Some(now) = now else { return Ok(()) };
            let again = found_again(seen, &now.body, tick);
            let Some(body) = again.and_then(|tick| ticked(&now.body, tick)) else {
                return Err("Someone else has just changed this text. Look at it again.".into());
            };
            let mut own = Editing::new(&now);
            own.text.body = body;
            // Someone else was quicker if it isn't saved.
            if self.send(&own, |_| {}).await?.0 == State::Saved {
                return Ok(());
            }
        }
        Err(TOO_BUSY.into())
    }

    fn type_in(self, change: impl FnOnce(&mut Text)) {
        self.editing.update(|own| {
            if let Some(own) = own {
                self.page.note.with_untracked(|note| {
                    own.typed(note.as_ref(), change);
                });
            }
        });
        self.state.set(State::Waiting);
        self.save_soon();
    }

    /// The keyboard begins a word, or is done with it, also without another text.
    fn composes(self, composing: bool) {
        self.composing.try_set_value(composing);
        if !composing && self.state.try_get_untracked() == Some(State::Waiting) {
            self.save_soon();
        }
    }

    /// After a pause in typing.
    fn save_soon(self) {
        self.typed.update_value(|n| *n = n.wrapping_add(1));
        let own = self.typed.get_value();
        let pause = if self.composing.get_value() {
            COMPOSING_MS
        } else {
            PAUSE_MS
        };
        set_timeout(
            move || {
                if self.typed.try_get_value() == Some(own) {
                    self.save();
                }
            },
            Duration::from_millis(pause),
        );
    }

    fn save(self) {
        if self.saving.get_value()
            || untrack(|| self.draft.is_unread())
            || !self.editing.with_untracked(Option::is_some)
        {
            return;
        }
        self.saving.set_value(true);
        spawn_local(async move {
            self.save_all().await;
            self.saving.try_set_value(false);
        });
    }

    fn change(&self, change: impl FnOnce(&mut Editing)) {
        self.editing.try_update(|own| {
            if let Some(own) = own {
                change(own);
            }
        });
    }

    fn has_changes(&self) -> Option<bool> {
        let changed = |own: &Option<Editing>| own.as_ref().is_some_and(Editing::is_changed);
        self.editing.try_with_untracked(changed)
    }

    /// Someone is done. That waits for a save that is on its way, too: whoever went back to the
    /// old text meanwhile has something to save as soon as the server has the other one.
    fn finish(self) {
        self.composing.set_value(false);
        let typed = self.typed.get_value();
        spawn_local(async move {
            if !self.wait_for_turn().await {
                return;
            }
            if self.has_changes() == Some(true) && !untrack(|| self.draft.is_unread()) {
                self.save_all().await;
            }
            self.saving.try_set_value(false);
            // Whoever goes on typing isn't done.
            let stays = self.typed.try_get_value() == Some(typed);
            if stays && self.has_changes() == Some(false) {
                self.close();
            }
        });
    }

    /// Until nothing is left, or a person has to decide.
    async fn save_all(self) {
        loop {
            let own = self.editing.try_get_untracked().flatten();
            let Some(own) = own else { return };
            let begins = |command: &UpdateNote| self.change(|now| now.sends(command));
            let sent = self.send(&own, begins).await;
            if self.editing.is_disposed() {
                return;
            }
            match &sent {
                // More can have been typed meanwhile. That goes over what was saved.
                Ok((_, Some(command))) => self.change(|now| now.saved(command)),
                Ok((State::Saved, None)) => self.change(Editing::refused),
                Ok(_) => {}
                Err(_) => self.give_up().await,
            }
            if self.editing.is_disposed() {
                return;
            }
            // Also if they went back to the text that the server has.
            if self.has_changes() == Some(false) {
                self.state.set(State::Saved);
                return;
            }
            // Whatever the answer was, it is about the text that was sent. The pause of a newer
            // one can have ended during that save, and then nobody else saves it.
            let same = |now: &Option<Editing>| now.as_ref().is_none_or(|now| now.text == own.text);
            // Unless nobody knows whether the server has the one that was sent.
            let unsure = |now: &Option<Editing>| now.as_ref().is_some_and(Editing::is_unsure);
            let waits = sent.is_err() && self.editing.with_untracked(unsure);
            if waits || self.editing.with_untracked(same) {
                self.state.set(match sent {
                    Ok((state, _)) => state,
                    Err(why) => State::Refused(why),
                });
                return;
            }
            // Half a word has a pause of its own.
            if self.composing.get_value() {
                self.state.set(State::Waiting);
                return;
            }
        }
    }

    /// The save failed. It can have got there all the same, which only counts for whoever typed
    /// something else since.
    async fn give_up(&self) {
        let is_newer = |own: &Option<Editing>| own.as_ref().is_some_and(Editing::is_newer);
        if self.editing.try_with_untracked(is_newer) != Some(true) {
            self.change(Editing::refused);
            return;
        }
        // Until the server says what it has, it stays unsaved.
        let Ok(now) = self.page.ask().await else {
            return;
        };
        if self.page.note.is_disposed() {
            return;
        }
        self.change(|own| {
            own.follow(&now);
            own.refused();
        });
        self.page.received(now);
    }

    /// Saves this text over whatever the note is by now, and returns what was
    /// saved. `begins` hears of each command before it leaves.
    async fn send(
        &self,
        own: &Editing,
        begins: impl Fn(&UpdateNote),
    ) -> Result<(State, Option<UpdateNote>), String> {
        let shell = self.page.shelf.shell;
        for _ in 0..TRIES {
            let now = self.page.note.try_get_untracked().flatten();
            let Some(now) = now else {
                return Ok((State::Waiting, None));
            };
            let command = match own.next(&now) {
                Next::Send(command) => *command,
                Next::Nothing => return Ok((State::Saved, None)),
                Next::Unnamed => return Ok((State::Unnamed, None)),
                Next::Contested => return Ok((State::Waiting, None)),
            };
            begins(&command);
            let failure = match shell.live().run(&command).await {
                Ok(revision) => {
                    if !self.page.note.is_disposed() {
                        self.page.received(applied(&now, &command, revision));
                    }
                    return Ok((State::Saved, Some(command)));
                }
                Err(failure) => failure,
            };
            if failure.code != Code::Conflict {
                return Err(failure.message);
            }
            let found = self.page.ask().await.map_err(|failure| failure.message)?;
            if found.summary.revision == command.revision {
                return Err(failure.message);
            }
            if self.page.note.is_disposed() {
                return Ok((State::Waiting, None));
            }
            self.page.received(found);
        }
        Err(TOO_BUSY.into())
    }

    /// What was typed and can't be saved, because the note is gone.
    pub fn left_over(&self) -> Option<String> {
        // Whoever may not see the note any more sees nothing of it but their own.
        if self.page.shelf.closed.get() || self.has_lost() {
            return self.lost.get();
        }
        self.editing.with(|own| {
            let own = own.as_ref().filter(|own| own.is_changed())?;
            Some(format!("{}\n\n{}", own.text.title, own.text.body))
        })
    }

    /// Whether there are words here that no store gave back when the notes were closed.
    pub fn has_lost(&self) -> bool {
        self.lost.with(Option::is_some)
    }

    /// Gives up the text of [`Writer::left_over`]. If this person wrote another one here earlier, it
    /// takes the place of that, because nobody has said anything about it yet.
    fn discard(self) {
        let next = self.editing.try_update(|own| {
            let own = own.as_mut();
            own.is_some_and(|own| own.take_earlier(None))
        });
        if next != Some(true) {
            self.close();
        }
    }

    pub fn close(self) {
        self.editing.set(None);
        self.state.set(State::Saved);
        self.lost.set(None);
    }
}

/// What was written in a note that is gone, one text after the other.
#[component]
pub fn LeftOver(writer: Writer) -> impl IntoView {
    let text = Memo::new(move |_| writer.left_over());
    let has_more = move || {
        let earlier = |own: &Option<Editing>| own.as_ref().is_some_and(|o| o.earlier().is_some());
        writer.editing.with(earlier)
    };
    view! {
        <Show when=move || text.with(Option::is_some)>
            <p>"This is what you wrote, and it wasn't saved. Copy what you need."</p>
            <pre tabindex="0" role="group" aria-label="What you wrote">
                {move || text.get()}
            </pre>
            <Show when=has_more>
                <p class="hint">
                    "You wrote something else here earlier. It is shown once you discard this."
                </p>
            </Show>
            <button class="button" type="button" on:click=move |_| writer.discard()>
                "Discard it"
            </button>
        </Show>
    }
}

/// The icon on the button, its name, what it does, and its key together with
/// Control or Command. Those of 1.x.
const MARKS: [(Icon, &str, Mark, &str); 9] = [
    (icons::BOLD, "Bold", Mark::Bold, "B"),
    (icons::ITALIC, "Italic", Mark::Italic, "I"),
    (icons::TYPE, "Heading", Mark::Heading, ""),
    (icons::LIST, "List", Mark::List, "Shift+8"),
    (icons::NUMBERED, "Numbered list", Mark::Numbers, "Shift+7"),
    (icons::CHECK, "Checklist", Mark::Ticks, ""),
    (icons::QUOTE, "Quote", Mark::Quote, ""),
    (icons::CODE, "Code", Mark::Code, "E"),
    (icons::LINK, "Link", Mark::Link, "K"),
];
/// The browser has the keys for these itself.
const STEPS: [(Icon, &str, &str, &str); 2] = [
    (icons::UNDO, "Undo", "undo", "Z"),
    (icons::REDO, "Redo", "redo", "Shift+Z"),
];

fn key_of(event: &KeyboardEvent) -> String {
    // Shift changes what a digit writes, and the keyboard decides into what.
    let code = event.code();
    let key = match code.strip_prefix("Digit") {
        Some(digit) => digit.to_owned(),
        None => event.key().to_uppercase(),
    };
    let shift = if event.shift_key() { "Shift+" } else { "" };
    format!("{shift}{key}")
}

/// `aria-keyshortcuts` and the tip of a button.
fn shown_key(name: &str, key: &str) -> (Option<String>, String) {
    if key.is_empty() {
        return (None, name.to_owned());
    }
    let mac = window()
        .navigator()
        .platform()
        .is_ok_and(|platform| platform.starts_with("Mac"));
    let (spoken, short) = if mac {
        ("Meta", "Cmd")
    } else {
        ("Control", "Ctrl")
    };
    (
        Some(format!("{spoken}+{key}")),
        format!("{name} ({short}+{key})"),
    )
}

type Act = Box<dyn Fn(&HtmlTextAreaElement)>;

/// The browser's own undo and redo, for those who have no keys for them.
fn step(area: &HtmlTextAreaElement, command: &str) {
    let _ = area.focus();
    let page: HtmlDocument = leptos::prelude::document().unchecked_into();
    let _ = page.exec_command(command);
}

/// Changes the text in the field as if it had been typed, so that the browser's
/// own undo takes it back.
fn put(area: &HtmlTextAreaElement, sign: Mark) {
    let text = area.value();
    let place = |at: Option<u32>| from_utf16(&text, at.unwrap_or(0) as usize);
    let start = place(area.selection_start().ok().flatten());
    let end = place(area.selection_end().ok().flatten());
    let edit = mark(&text, start, end, sign);
    let units = |text: &str, at: usize| u32::try_from(to_utf16(text, at)).unwrap_or(u32::MAX);
    let _ = area.focus();
    let _ = area.set_selection_range(units(&text, edit.start), units(&text, edit.end));
    let page: HtmlDocument = leptos::prelude::document().unchecked_into();
    let done = if edit.with.is_empty() {
        page.exec_command("delete")
    } else {
        page.exec_command_with_show_ui_and_value("insertText", false, &edit.with)
    };
    if !matches!(done, Ok(true)) {
        return;
    }
    let text = area.value();
    let (from, to) = edit.select;
    let _ = area.set_selection_range(units(&text, from), units(&text, to));
}

#[component]
pub fn Form(writer: Writer, edits: Memo<bool>) -> impl IntoView {
    let (page, editing, node) = (writer.page, writer.editing, writer.node);
    let preview = RwSignal::new(false);
    // For both fields.
    let begins = window_event_listener(ev::compositionstart, move |_| writer.composes(true));
    let ends = window_event_listener(ev::compositionend, move |_| writer.composes(false));
    on_cleanup(move || {
        begins.remove();
        ends.remove();
        writer.composing.try_set_value(false);
    });
    let id = fresh_id("note");
    let title = RwSignal::new(
        editing
            .with_untracked(|own| own.as_ref().map(|own| own.text.title.clone()))
            .unwrap_or_default(),
    );
    // The field and the note follow each other.
    Effect::new(move |_| {
        let typed = title.get();
        let differs = |own: &Option<Editing>| own.as_ref().is_some_and(|o| o.text.title != typed);
        if editing.with_untracked(differs) {
            writer.type_in(|text| text.title = typed);
        }
    });
    Effect::new(move |_| {
        let now = editing.with(|own| own.as_ref().map(|own| own.text.title.clone()));
        if let Some(now) = now.filter(|now| title.with_untracked(|title| title != now)) {
            title.set(now);
        }
    });
    let body = move || {
        editing
            .with(|own| own.as_ref().map(|own| own.text.body.clone()))
            .unwrap_or_default()
    };
    let contested = Memo::new(move |_| {
        editing.with(|own| {
            own.as_ref().is_some_and(|own| {
                page.note
                    .with(|note| note.as_ref().is_some_and(|note| own.is_contested(note)))
            })
        })
    });
    // It comes before what others wrote: only one of the two can go over that.
    let chooses = Memo::new(move |_| {
        editing.with(|own| own.as_ref().is_some_and(|own| own.earlier().is_some()))
    });
    let over = move || {
        let length = body().chars().count();
        let over = length.saturating_sub(MAX_BODY);
        (over > 0).then(|| format!("This is {over} characters too long to be saved."))
    };
    let state = move || {
        if chooses.get() {
            return "Not saved: choose first which of your two texts to keep.".to_owned();
        }
        if contested.get() {
            return "Not saved: someone else has changed the same text.".to_owned();
        }
        match writer.state.get() {
            State::Saved => "Saved".into(),
            State::Waiting => "Not saved yet…".into(),
            State::Unnamed => "Not saved: a note needs a title.".into(),
            State::Refused(why) => format!("Not saved. {why}"),
        }
    };
    let done = move |_| {
        if writer.has_changes() == Some(false) && !writer.saving.get_value() {
            writer.close();
        } else {
            writer.finish();
        }
    };
    let keys = move |event: KeyboardEvent| {
        if !(event.ctrl_key() || event.meta_key()) || event.alt_key() || composes(&event) {
            return;
        }
        let key = key_of(&event);
        let own = MARKS.iter().find(|(.., own)| *own == key);
        let sign = own.map(|(_, _, sign, _)| *sign);
        if sign.is_none() && key != "S" {
            return;
        }
        event.prevent_default();
        match (sign, node.get_untracked()) {
            (Some(sign), Some(area)) => put(&area, sign),
            _ => writer.save(),
        }
    };
    let button = move |face: Icon, name: &'static str, key: &'static str, act: Act| {
        let (keys, tip) = shown_key(name, key);
        view! {
            <button
                class="icon-button"
                type="button"
                aria-label=name
                aria-keyshortcuts=keys
                data-tip=tip
                on:click=move |_| {
                    if let Some(area) = node.get_untracked() {
                        act(&area);
                    }
                }
            >
                {icon(face)}
            </button>
        }
    };
    let buttons = MARKS
        .map(|(face, name, sign, key)| {
            button(
                face,
                name,
                key,
                Box::new(move |area: &HtmlTextAreaElement| put(area, sign)),
            )
        })
        .collect_view();
    let steps = STEPS
        .map(|(face, name, command, key)| {
            button(
                face,
                name,
                key,
                Box::new(move |area: &HtmlTextAreaElement| step(area, command)),
            )
        })
        .collect_view();
    view! {
        <Show when=move || chooses.get()>
            <Earlier writer />
        </Show>
        <Show when=move || contested.get() && !chooses.get()>
            <Theirs writer />
        </Show>
        <Show when=move || !edits.get()>
            <p class="problem">"You can't change this note any more. Copy what you need."</p>
        </Show>
        <TextField label="Title" value=title />
        <div class="actions" role="group" aria-label="Formatting">
            {buttons} {steps}
            <button
                class="button"
                type="button"
                aria-pressed=move || preview.get().to_string()
                on:click=move |_| preview.update(|on| *on = !*on)
            >
                "Preview"
            </button>
        </div>
        <div class="writing" class:split=move || preview.get()>
            <div class="field">
                <label for=id.clone()>"Text, with Markdown"</label>
                <textarea
                    id=id
                    rows="20"
                    autocomplete="off"
                    node_ref=node
                    prop:value=body
                    on:keydown=keys
                    on:input=move |event| {
                        let text = event_target_value(&event);
                        writer.type_in(|own| own.body = text);
                    }
                ></textarea>
            </div>
            <Show when=move || preview.get()>
                <div class="paper document-text" role="region" aria-label="Preview">
                    {move || document(&body(), 1, None)}
                </div>
            </Show>
        </div>
        <p class="problem" role="alert">
            {over}
        </p>
        <div class="actions">
            <button class="button primary" type="button" on:click=done>
                "Done"
            </button>
            <p class="hint" role="status">
                {state}
            </p>
        </div>
    }
}

/// What this person wrote here at another time, against what stands here.
#[component]
fn Earlier(writer: Writer) -> impl IntoView {
    let shown = move || {
        let own = writer.editing.get()?;
        let earlier = own.earlier()?.clone();
        let renamed = (earlier.title.trim() != own.text.title.trim()).then(|| {
            view! { <p>"The earlier title: " <strong>{earlier.title}</strong></p> }
        });
        Some(view! { {renamed} <Changes before=own.text.body after=earlier.body /> })
    };
    let choose = move |takes: bool| {
        writer.editing.update(|own| {
            let Some(own) = own else { return };
            if takes {
                let take = |note: &Option<Note>| own.take_earlier(note.as_ref());
                writer.page.note.with_untracked(take);
            } else {
                own.keep_this();
            }
        });
        writer.save();
    };
    view! {
        <div class="theirs" role="status">
            <p>
                "You wrote something else here earlier, and it was never saved. This is what would change here with the earlier text:"
            </p>
            {shown}
            <div class="actions">
                <button class="button" type="button" on:click=move |_| choose(false)>
                    "Keep this one"
                </button>
                <button class="button" type="button" on:click=move |_| choose(true)>
                    "Take the earlier one"
                </button>
            </div>
        </div>
    }
}

/// What the other person wrote, against what stands here.
#[component]
fn Theirs(writer: Writer) -> impl IntoView {
    let page = writer.page;
    let shown = move || {
        let mine = writer.editing.get()?.text;
        let note = page.note.get()?;
        let theirs = note.summary.title;
        let renamed = (theirs != mine.title).then(|| {
            view! { <p>"Their title: " <strong>{theirs}</strong></p> }
        });
        Some(view! { {renamed} <Changes before=mine.body after=note.body /> })
    };
    let keep = move |_| {
        writer.editing.update(|own| {
            page.note.with_untracked(|note| {
                if let (Some(own), Some(note)) = (own, note) {
                    own.accept(note);
                }
            });
        });
        writer.save();
    };
    let take = move |_| {
        let theirs = page
            .note
            .with_untracked(|note| note.as_ref().map(Editing::new));
        writer.editing.set(theirs);
        writer.state.set(State::Saved);
    };
    view! {
        <div class="theirs" role="status">
            <p>
                "Someone else has changed this meanwhile. This is what would change here with their version:"
            </p>
            {shown}
            <div class="actions">
                <button class="button" type="button" on:click=keep>
                    "Keep mine"
                </button>
                <button class="button" type="button" on:click=take>
                    "Take theirs"
                </button>
            </div>
        </div>
    }
}

/// Two texts line by line, with what is far from a change left out.
#[component]
pub fn Changes(before: String, after: String) -> impl IntoView {
    let all = lines(&before, &after);
    let line = |line: &aulora_client_notes::Line<'_>| {
        let (class, spoken) = match line.kind {
            Kind::Same => ("same", ""),
            Kind::Removed => ("removed", "Removed: "),
            Kind::Added => ("added", "Added: "),
        };
        view! {
            <li class=class>
                <span class="spoken">{spoken}</span>
                {line.text.to_owned()}
            </li>
        }
        .into_any()
    };
    let parts: Vec<AnyView> = folded(&all, 3)
        .into_iter()
        .map(|part| match part {
            Part::Lines(lines) => lines.iter().map(line).collect_view().into_any(),
            Part::Skipped(count) => {
                view! { <li class="hint">{format!("{count} lines are the same")}</li> }.into_any()
            }
        })
        .collect();
    view! {
        <ol role="list" class="changes" aria-label="Changes">
            {parts}
        </ol>
    }
}
