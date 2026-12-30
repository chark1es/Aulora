//! One transcript: its text, also while people speak, corrections, and its summary.
use crate::{has, library::title, model::on_change, summary, time::moment};
use aulora_api::{
    Id,
    access::{Addon, Permission},
    transcripts::{
        DeleteTranscript, EditLine, ExportTranscript, GetTranscript, Line, LineCursor, ListLines,
        RenameTranscript, StopTranscript, TranscriptDetail, TranscriptStatus,
    },
};
use aulora_client_calls::transcript::{Reading, WHO_IS_MISSING, at, length, stream};
use aulora_web_client::StreamUpdate;
use aulora_web_identity::{act, run};
use aulora_web_shell::{Place, Route, Shell, follow_stream, pause};
use aulora_web_ui::{Confirm, Dialog, For, Show, Text, TextArea, TextField};
use aulora_web_workspace::workspace;
use js_sys::Array;
use leptos::{html, prelude::*, task::spawn_local};
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Blob, HtmlAnchorElement, ScrollIntoViewOptions, ScrollLogicalPosition, Url};

/// How many seconds later a page that didn't come is asked for again.
const AGAIN: [u64; 2] = [1, 4];

/// One turn as it is drawn. Another text or name is another key.
#[derive(Clone, PartialEq, Hash)]
struct Said {
    name: String,
    is_guest: bool,
    start_ms: i64,
    lines: Vec<(Id, String)>,
    edited: bool,
}

/// What the page of one transcript holds.
#[derive(Clone, Copy)]
pub struct Sheet {
    pub shell: Shell,
    pub id: StoredValue<Id>,
    reading: RwSignal<Reading>,
    pub detail: RwSignal<Option<TranscriptDetail>>,
    /// Why that couldn't be read.
    pub unread: RwSignal<Option<String>>,
    refused: RwSignal<Option<String>>,
    /// Older lines are on their way.
    loading: RwSignal<bool>,
    /// Some of them couldn't be loaded, so there is a gap.
    gap: RwSignal<bool>,
    /// Where the next page begins. Nothing is the start.
    next: StoredValue<Option<LineCursor>>,
    /// Changes when the text isn't for this reader any more, or begins anew. Nothing that was asked
    /// before counts.
    round: StoredValue<u32>,
    /// The last question about the summary. Only its answer counts.
    asked: StoredValue<u32>,
    /// Or only the newest lines, beside a call.
    whole: bool,
}

impl Sheet {
    /// It ends with the view that it is made for.
    fn open(shell: Shell, id: Id, whole: bool) -> Self {
        let from = stream(&id);
        let sheet = Self {
            shell,
            id: StoredValue::new(id),
            reading: RwSignal::new(Reading::default()),
            detail: RwSignal::new(None),
            unread: RwSignal::new(None),
            refused: RwSignal::new(None),
            loading: RwSignal::new(false),
            gap: RwSignal::new(false),
            next: StoredValue::new(None),
            round: StoredValue::new(0),
            asked: StoredValue::new(0),
            whole,
        };
        // A meeting's people may read it, and a channel's.
        let may = || {
            workspace().channels().with(|_| ());
            has(Addon::Transcription) && workspace().me().with(Option::is_some)
        };
        follow_stream(shell, from, may, move |update| sheet.hear(update));
        sheet
    }

    fn hear(self, update: &StreamUpdate) {
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                self.refused.set(None);
                self.reading.update(|reading| {
                    reading.begin(data);
                });
                if self.whole {
                    self.ask();
                    // Corrections can be among what is missing, also of pages that are here.
                    self.round.update_value(|round| *round += 1);
                    self.next.set_value(None);
                    self.loading.set(false);
                    self.catch_up();
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => {
                self.reading.update(|reading| {
                    reading.hear(kind, data);
                });
                if self.whole && kind == "transcript" {
                    self.ask();
                }
            }
            StreamUpdate::Closed(failure) => {
                self.round.update_value(|round| *round += 1);
                self.asked.update_value(|asked| *asked += 1);
                self.next.set_value(None);
                self.loading.set(false);
                self.gap.set(false);
                self.reading.set(Reading::default());
                self.detail.set(None);
                self.unread.set(None);
                self.refused.set(Some(failure.message.clone()));
            }
            _ => {}
        }
    }

    /// The summary isn't in the stream.
    pub fn ask(self) {
        let next = |asked: &mut u32| {
            *asked += 1;
            *asked
        };
        // A command can have its answer after this view is gone.
        let Some(own) = self.asked.try_update_value(next) else {
            return;
        };
        let question = GetTranscript {
            transcript: self.id.get_value(),
        };
        spawn_local(async move {
            let answer = self.shell.http().ask(&question).await;
            if self.asked.try_get_value() != Some(own) {
                return;
            }
            match answer {
                Ok(found) => {
                    self.unread.try_set(None);
                    self.detail.try_set(Some(found));
                }
                Err(failure) => {
                    self.unread.try_set(Some(failure.message));
                }
            }
        });
    }

    /// The stream has only the newest lines. This brings all from the start, or from where it
    /// failed before. A page that doesn't come is asked for a few times, and then the reader is
    /// told that something is missing.
    fn catch_up(self) {
        if self.loading.get_untracked() {
            return;
        }
        self.loading.set(true);
        self.gap.set(false);
        let transcript = self.id.get_value();
        let round = self.round.get_value();
        spawn_local(async move {
            let mut pauses = AGAIN.iter();
            loop {
                let question = ListLines {
                    transcript: transcript.clone(),
                    after: self.next.try_get_value().flatten(),
                };
                let _ = self.reading.try_update_untracked(Reading::asks);
                let answer = self.shell.http().ask(&question).await;
                if self.round.try_get_value() != Some(round) {
                    return;
                }
                if let Ok(page) = answer {
                    self.reading.update(|reading| reading.add_page(page.lines));
                    self.next.set_value(page.next);
                    if page.next.is_none() {
                        break;
                    }
                    pauses = AGAIN.iter();
                } else if let Some(seconds) = pauses.next() {
                    pause(Duration::from_secs(*seconds)).await;
                } else {
                    self.gap.set(true);
                    break;
                }
                if self.round.try_get_value() != Some(round) {
                    return;
                }
            }
            self.loading.set(false);
        });
    }

    fn turns(self) -> Vec<Said> {
        self.reading.with(|reading| {
            let turns = reading.turns();
            let said = turns.iter().map(|turn| Said {
                name: turn.name.to_owned(),
                is_guest: turn.is_guest,
                start_ms: turn.start_ms,
                lines: turn
                    .lines
                    .iter()
                    .map(|line: &&Line| (line.id.clone(), line.text.clone()))
                    .collect(),
                edited: turn.lines.iter().any(|line| line.edited),
            });
            said.collect()
        })
    }
}

pub fn page(shell: Shell, place: Place) -> AnyView {
    let Route::Transcript(id) = place.route.get_untracked() else {
        return ().into_any();
    };
    let visible = place.visible;
    let sheet = Sheet::open(shell, id, true);
    let transcript =
        Memo::new(move |_| sheet.reading.with(|reading| reading.transcript().cloned()));
    let name = Memo::new(move |_| {
        transcript.with(|one| one.as_ref().map_or_else(|| "Transcript".to_owned(), title))
    });
    on_change(move || {
        name.with(|_| ());
        if visible.get() {
            shell.retitle();
        }
    });
    let here = Memo::new(move |_| transcript.with(Option::is_some));
    let about = move || {
        transcript.with(|one| {
            one.as_ref().map_or(String::new(), |one| {
                let when = moment(one.started_at, shell.live().server_time());
                format!("{when} · {}", length(one))
            })
        })
    };
    let expires = move || {
        let at = transcript.with(|one| one.as_ref()?.expires_at)?;
        let when = moment(at, shell.live().server_time());
        Some(format!("It is deleted by itself: {when}."))
    };
    view! {
        <div class="page">
            <p>
                <a href=Route::Meetings.to_string()>"All meetings and transcripts"</a>
            </p>
            <h1>{move || name.get()}</h1>
            <Show
                when=move || here.get()
                fallback=move || {
                    view! {
                        <p role="status">
                            {move || sheet.refused.get().unwrap_or_else(|| "Loading…".into())}
                        </p>
                    }
                }
            >
                <p class="hint">{about} " " {expires}</p>
                {actions(sheet, transcript)}
                {summary::section(sheet)}
                <h2>"What was said"</h2>
                <p class="hint">{WHO_IS_MISSING}</p>
                {text(sheet, transcript)}
            </Show>
        </div>
    }
    .into_any()
}

/// How far from its end the text may stand and still follow it, in pixels.
const NEAR: i32 = 48;

/// The newest of what is said, beside the call. It follows the end until somebody
/// scrolls back.
pub fn along(shell: Shell, id: Id) -> AnyView {
    let address = Route::Transcript(id.clone()).to_string();
    let sheet = Sheet::open(shell, id, false);
    let list = NodeRef::<html::Div>::new();
    // Whether it follows, and where it stood last.
    let follows = StoredValue::new((true, 0));
    // The first lines are on their way.
    let opens = StoredValue::new(true);
    on_change(move || {
        let is_empty = sheet.reading.with(|reading| reading.turns().is_empty());
        let Some(list) = list.get() else { return };
        if !follows.get_value().0 {
            return;
        }
        let first = !is_empty && opens.get_value();
        opens.set_value(opens.get_value() && !first);
        // The new lines are drawn by then.
        request_animation_frame(move || {
            list.set_scroll_top(list.scroll_height());
            if first {
                // A small page can have its end below what is to be seen.
                let nearest = ScrollIntoViewOptions::new();
                nearest.set_block(ScrollLogicalPosition::Nearest);
                list.scroll_into_view_with_scroll_into_view_options(&nearest);
            }
        });
    });
    let look = move |_| {
        if let Some(list) = list.get_untracked() {
            let top = list.scroll_top();
            let below = list.scroll_height() - top - list.client_height();
            // New lines can be there before this hears of the last step to the end. Only
            // somebody who reads goes back.
            follows.update_value(|(follows, last)| {
                *follows = below <= NEAR || (*follows && top >= *last);
                *last = top;
            });
        }
    };
    let state = move || {
        sheet.refused.get().unwrap_or_else(|| {
            let none = sheet.reading.with(|reading| reading.turns().is_empty());
            let text = if none {
                "Nothing has been written down yet."
            } else {
                ""
            };
            text.to_owned()
        })
    };
    view! {
        <section class="along" aria-label="Text of the call">
            <p role="status">{state}</p>
            // By keyboard it can be scrolled as well.
            <div class="along-text" node_ref=list tabindex="0" on:scroll=look>
                <ol role="list" class="turns" aria-label="What was said">
                    <For each=move || sheet.turns() key=Clone::clone let(said)>
                        <li>
                            <p class="head">
                                <span class="by">{said.name.clone()}</span>
                                {said.is_guest.then_some(" (guest) ")}
                                <span class="hint">{at(said.start_ms)}</span>
                            </p>
                            <p>
                                {said
                                    .lines
                                    .iter()
                                    .map(|(_, text)| text.trim())
                                    .collect::<Vec<_>>()
                                    .join(" ")}
                            </p>
                        </li>
                    </For>
                </ol>
            </div>
            // Last, so that what is said has its place on a small page.
            <p class="hint">
                {WHO_IS_MISSING} " " <a href=address>"Open the whole transcript"</a>
            </p>
        </section>
    }
    .into_any()
}

type Shown = Memo<Option<aulora_api::transcripts::Transcript>>;

fn actions(sheet: Sheet, transcript: Shown) -> AnyView {
    let shell = sheet.shell;
    let is = move |status: TranscriptStatus| {
        transcript.with(|one| one.as_ref().is_some_and(|one| one.status == status))
    };
    let edits = move || transcript.with(|one| one.as_ref().is_some_and(|one| one.can_edit));
    let (renaming, deleting) = (RwSignal::new(false), RwSignal::new(false));
    let new = Text::new("");
    // Somebody else can rename it while the dialog is open.
    on_change(move || {
        let now = transcript.with(|one| Some(one.as_ref()?.title.clone().unwrap_or_default()));
        if let Some(now) = now
            && renaming.get()
        {
            new.follow(now);
        }
    });
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Both titles stand there while somebody has to choose.
        let Some(title) = new.ready() else { return };
        let title = title.trim().to_owned();
        let command = RenameTranscript {
            transcript: sheet.id.get_value(),
            title: title.clone(),
            before: Some(new.seen()),
        };
        run(shell, command, move |()| {
            if new.value.is_disposed() {
                return;
            }
            new.saved(title);
            // They can have gone on writing meanwhile.
            if !untrack(|| new.is_changed()) {
                renaming.try_set(false);
            }
        });
    };
    let delete = Callback::new(move |()| {
        let from = shell.route().get_untracked();
        let command = DeleteTranscript {
            transcript: sheet.id.get_value(),
        };
        run(shell, command, move |()| {
            shell.follow(from.as_ref(), &Route::Meetings);
        });
    });
    view! {
        <div class="actions">
            <Show when=move || is(TranscriptStatus::Active) && edits()>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        let transcript = sheet.id.get_value();
                        run(shell, StopTranscript { transcript }, |()| {});
                    }
                >
                    "Stop the transcript"
                </button>
            </Show>
            <Show when=edits>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        let title = transcript.with_untracked(|one| one.as_ref()?.title.clone());
                        new.reset(title.unwrap_or_default());
                        renaming.set(true);
                    }
                >
                    "Rename"
                </button>
            </Show>
            <button
                class="button"
                type="button"
                on:click=move |_| spawn_local(export(sheet))
            >
                "Save as a file"
            </button>
            <Show when=move || {
                workspace().can(Permission::ManageTranscription) && !is(TranscriptStatus::Active)
            }>
                <button class="button danger" type="button" on:click=move |_| deleting.set(true)>
                    "Delete"
                </button>
            </Show>
        </div>
        <Dialog open=renaming title="Rename the transcript">
            <form on:submit=rename>
                <TextField
                    label="Title"
                    value=new.value
                    required=false
                    hint="Without one, the next summary chooses it."
                />
                {new.meanwhile()}
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
        </Dialog>
        <Confirm
            open=deleting
            title="Delete this transcript?"
            text="Its text and its summary are gone for everyone. This can't be undone."
            action="Delete"
            on_yes=delete
        />
    }
    .into_any()
}

fn text(sheet: Sheet, transcript: Shown) -> AnyView {
    let edits = move || transcript.with(|one| one.as_ref().is_some_and(|one| one.can_edit));
    let correcting = RwSignal::new(None::<Said>);
    let open = RwSignal::new(false);
    on_change(move || open.set(correcting.with(Option::is_some)));
    on_change(move || {
        // Closed by Escape or its own button.
        if !open.get() && correcting.with_untracked(Option::is_some) {
            correcting.set(None);
        }
    });
    let none =
        move || !sheet.loading.get() && sheet.reading.with(|reading| reading.turns().is_empty());
    view! {
        <Show when=none>
            <p>"Nothing has been written down yet."</p>
        </Show>
        <ol role="list" class="turns" aria-label="What was said">
            <For each=move || sheet.turns() key=Clone::clone let(said)>
                {
                    let name = said.name.clone();
                    let whole: Vec<&str> = said.lines.iter().map(|(_, text)| text.trim()).collect();
                    let whole = whole.join(" ");
                    let label = format!("Correct what {name} said at {}", at(said.start_ms));
                    let own = StoredValue::new(said.clone());
                    view! {
                        <li>
                            <p class="head">
                                <span class="by">{name}</span>
                                {said.is_guest.then_some(" (guest) ")}
                                <span class="hint">{at(said.start_ms)}</span>
                                {said
                                    .edited
                                    .then(|| view! { <span class="hint">"Corrected"</span> })}
                                <Show when=edits>
                                    <button
                                        class="button"
                                        type="button"
                                        aria-label=label.clone()
                                        on:click=move |_| correcting.set(Some(own.get_value()))
                                    >
                                        "Correct"
                                    </button>
                                </Show>
                            </p>
                            <p>{whole}</p>
                        </li>
                    }
                }
            </For>
        </ol>
        <p role="status">
            {move || sheet.loading.get().then_some("Loading the rest…")}
        </p>
        <Show when=move || sheet.gap.get()>
            <p class="notice" role="alert">
                "Some of what was said is missing here, because it couldn't be loaded."
                <button class="button" type="button" on:click=move |_| sheet.catch_up()>
                    "Try again"
                </button>
            </p>
        </Show>
        <Dialog open title="Correct what was said">
            {correcting.get_untracked().map(|said| correction(sheet, said, correcting))}
        </Dialog>
    }
    .into_any()
}

/// A field for each recognized part. Only what changed is sent.
fn correction(sheet: Sheet, said: Said, correcting: RwSignal<Option<Said>>) -> AnyView {
    let lines = said.lines.into_iter();
    let lines: Vec<(Id, Text)> = lines.map(|(id, text)| (id, Text::new(text))).collect();
    let fields: Vec<AnyView> = lines
        .iter()
        .enumerate()
        .map(|(at, (_, text))| {
            let (label, text) = (format!("Part {}", at + 1), *text);
            view! {
                <TextArea label value=text.value />
                {text.meanwhile()}
            }
            .into_any()
        })
        .collect();
    let lines = StoredValue::new(lines);
    // Somebody else can correct the same meanwhile.
    on_change(move || {
        let now = sheet.turns();
        lines.with_value(|lines| {
            for (id, text) in lines {
                let mut all = now.iter().flat_map(|said| &said.lines);
                if let Some((_, now)) = all.find(|(own, _)| own == id) {
                    text.follow(now.clone());
                }
            }
        });
    });
    sheet.shell.protect(Signal::derive(move || {
        lines.with_value(|lines| lines.iter().any(|(_, text)| text.is_changed()))
    }));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Both texts stand there while somebody has to choose.
        if lines.with_value(|lines| lines.iter().any(|(_, text)| text.ready().is_none())) {
            return;
        }
        let changed: Vec<(Text, EditLine)> = lines.with_value(|lines| {
            let new = lines.iter().filter_map(|(id, text)| {
                let command = EditLine {
                    line: id.clone(),
                    text: text.change()?.trim().to_owned(),
                    before: Some(text.seen()),
                };
                Some((*text, command))
            });
            new.collect()
        });
        spawn_local(async move {
            for (text, command) in changed {
                if act(sheet.shell, &command).await.is_none() {
                    return;
                }
                text.saved(command.text);
            }
            // They can have gone on writing meanwhile, or have closed this and opened another
            // one, and then these fields are gone.
            let is_left = lines.try_with_value(|lines| {
                let is_changed = |(_, text): &(Id, Text)| untrack(|| text.is_changed());
                lines.iter().any(is_changed)
            });
            if is_left == Some(false) {
                correcting.try_set(None);
            }
        });
    };
    view! {
        <form on:submit=submit>
            <p>{said.name}</p>
            {fields}
            <button class="button primary" type="submit">
                "Save"
            </button>
        </form>
    }
    .into_any()
}

/// Puts the parts together, and hands the browser one file.
async fn export(sheet: Sheet) {
    let transcript = sheet.id.get_value();
    let (mut after, parts) = (None, Array::new());
    loop {
        let question = ExportTranscript {
            transcript: transcript.clone(),
            after,
        };
        match sheet.shell.http().ask(&question).await {
            Ok(part) => {
                parts.push(&JsValue::from_str(&part.text));
                after = part.next;
            }
            Err(failure) => return sheet.shell.tell(failure.message),
        }
        if after.is_none() {
            break;
        }
    }
    if save(&parts).is_err() {
        sheet.shell.tell("This browser couldn't save the file.");
    }
}

fn save(parts: &Array) -> Result<(), JsValue> {
    let file = Blob::new_with_str_sequence(parts)?;
    let address = Url::create_object_url_with_blob(&file)?;
    let link: HtmlAnchorElement = document().create_element("a")?.unchecked_into();
    link.set_href(&address);
    link.set_download("transcript.md");
    link.click();
    // After the browser has taken it.
    set_timeout(
        move || {
            let _ = Url::revoke_object_url(&address);
        },
        Duration::from_secs(60),
    );
    Ok(())
}
