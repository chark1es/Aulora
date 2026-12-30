//! Every transcript, the newest first, and a search through what was said.
use crate::{Listener, has, model::on_change, time::moment};
use aulora_api::{
    access::{Addon, Permission},
    transcripts::{
        Hit, ListTranscripts, SearchCursor, SearchTranscripts, Service, Transcript,
        TranscriptStatus,
    },
};
use aulora_client_calls::transcript::{LIBRARY, Shelf, at, is_called, length};
use aulora_web_client::StreamUpdate;
use aulora_web_shell::{Part, Route, Shell, follow_stream, piece};
use aulora_web_ui::{Dialog, For, Show, TextField};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// How many answers without a hit one search waits for. Each reads a part of all.
const PATIENCE: usize = 20;

/// Where it was, unless the reader can't see that channel.
fn place(transcript: &Transcript) -> Option<String> {
    let channel = workspace().channel(transcript.channel.as_ref()?)?;
    Some(workspace().title(&channel))
}

/// What a transcript is called: its own title, or its place.
pub fn title(transcript: &Transcript) -> String {
    let title = transcript.title.clone();
    title
        .or_else(|| place(transcript))
        .unwrap_or_else(|| "Call".into())
}

pub fn library(shell: Shell, settings: Part) -> AnyView {
    let shelf = RwSignal::new(None::<Shelf>);
    let closed = RwSignal::new(None::<String>);
    let may = || has(Addon::Transcription) && workspace().me().with(Option::is_some);
    follow_stream(shell, LIBRARY, may, move |update| match update {
        StreamUpdate::Snapshot { data, .. } => {
            let mut new = Shelf::default();
            if new.begin(data) {
                closed.set(None);
                shelf.set(Some(new));
            }
        }
        StreamUpdate::Event {
            kind,
            data: Some(data),
            ..
        } => shelf.update(|shelf| {
            shelf.get_or_insert_default().hear(kind, data);
        }),
        StreamUpdate::Closed(failure) => {
            shelf.set(None);
            closed.set(Some(failure.message.clone()));
        }
        _ => {}
    });
    let name = RwSignal::new(String::new());
    let all = move || {
        let wanted = name.get();
        let mut all = shelf.with(|shelf| shelf.as_ref().map_or(vec![], |s| s.all().to_vec()));
        all.retain(|one| is_called(&title(one), place(one).as_deref(), &wanted));
        all
    };
    let none = move || shelf.with(|shelf| shelf.as_ref().is_some_and(|s| s.all().is_empty()));
    let service = Memo::new(move |_| {
        shelf.with(|shelf| shelf.as_ref().and_then(|shelf| shelf.service().cloned()))
    });
    let (more, busy) = (RwSignal::new(true), RwSignal::new(false));
    let older = move |_| {
        let last = shelf.with_untracked(|shelf| {
            let last = shelf.as_ref()?.all().last()?;
            Some(SearchCursor {
                started_at: last.started_at,
                transcript: last.id.clone(),
                after: None,
            })
        });
        busy.set(true);
        spawn_local(async move {
            let found = shell.http().ask(&ListTranscripts { before: last }).await;
            busy.try_set(false);
            match found {
                Ok(found) => {
                    more.try_set(!found.is_empty());
                    shelf.try_update(|shelf| shelf.get_or_insert_default().extend(found));
                }
                Err(failure) => shell.tell(failure.message),
            }
        });
    };
    view! {
        <section class="of-day">
            <h2>"Transcripts"</h2>
            <p role="status">{move || closed.get()}</p>
            <Show when=|| {
                workspace().can(Permission::ManageTranscription)
            }>{arrange(shell, service, settings)}</Show>
            <Show when=none>
                <p>"When somebody starts a transcript in a call, it appears here."</p>
            </Show>
            <Show when=move || shelf.with(Option::is_some) && !none()>
                {search(shell)}
                <TextField label="Filter by title or channel" value=name required=false />
                <p role="status">
                    {move || {
                        let words = if more.get() {
                            "None of these is called that. There are older ones."
                        } else {
                            "No transcript is called that."
                        };
                        all().is_empty().then_some(words)
                    }}
                </p>
                <ul role="list" class="rows" aria-label="Transcripts">
                    <For
                        each=all
                        key=|one: &Transcript| {
                            (one.id.clone(), one.title.clone(), one.ended_at, one.lines)
                        }
                        let(one)
                    >
                        {row(shell, one)}
                    </For>
                </ul>
                <Show when=move || more.get()>
                    <button
                        class="button"
                        type="button"
                        disabled=move || busy.get()
                        on:click=older
                    >
                        "Show older ones"
                    </button>
                </Show>
            </Show>
        </section>
    }
    .into_any()
}

/// The settings, for whoever opens them.
fn arrange(shell: Shell, service: Memo<Option<Service>>, settings: Part) -> AnyView {
    let open = RwSignal::new(false);
    view! {
        <button class="button" type="button" on:click=move |_| open.set(true)>
            "Settings for transcripts"
        </button>
        <Dialog open title="Settings for transcripts">
            {
                provide_context(Listener { service, open });
                piece(shell, settings, "stack")
            }
        </Dialog>
    }
    .into_any()
}

fn row(shell: Shell, one: Transcript) -> AnyView {
    let link = Route::Transcript(one.id.clone()).to_string();
    let lines = if one.lines == 1 { "line" } else { "lines" };
    let long = match one.status {
        TranscriptStatus::Ending => "Finishing".to_owned(),
        _ => length(&one),
    };
    let about = format!("{long} · {} {lines}", one.lines);
    let when = moment(one.started_at, shell.live().server_time());
    view! {
        <li class="row">
            <span class="meeting">
                <a href=link>{move || title(&one)}</a>
                <span class="hint">{when}</span>
            </span>
            <span class="hint">{about}</span>
        </li>
    }
    .into_any()
}

/// The server opens and reads the sealed text for each question, a part at a time.
fn search(shell: Shell) -> AnyView {
    let text = RwSignal::new(String::new());
    let hits = RwSignal::new(Vec::<Hit>::new());
    let next = RwSignal::new(None::<SearchCursor>);
    let (busy, said) = (RwSignal::new(false), RwSignal::new(String::new()));
    let round = StoredValue::new(0_u32);
    // What the hits that are shown are about. The field can have something else by now.
    let asked = StoredValue::new(String::new());
    let look = move |after: Option<SearchCursor>| {
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        if after.is_none() {
            asked.set_value(text.get_untracked().trim().to_owned());
            hits.set(vec![]);
            next.set(None);
        }
        let wanted = asked.get_value();
        if wanted.is_empty() {
            busy.set(false);
            said.set(String::new());
            return;
        }
        busy.set(true);
        said.set("Searching…".into());
        spawn_local(async move {
            let mut after = after;
            for _ in 0..PATIENCE {
                let question = SearchTranscripts {
                    text: wanted.clone(),
                    after,
                };
                let found = shell.http().ask(&question).await;
                // Something else was looked for, or the view is gone.
                if round.try_get_value() != Some(own) {
                    return;
                }
                let found = match found {
                    Ok(found) => found,
                    Err(failure) => {
                        busy.set(false);
                        said.set(failure.message);
                        return;
                    }
                };
                after = found.next;
                let some = !found.hits.is_empty();
                hits.update(|hits| hits.extend(found.hits));
                if some || after.is_none() {
                    break;
                }
            }
            busy.set(false);
            said.set(match (hits.with_untracked(Vec::len), after.is_some()) {
                (0, false) => "Nobody said that.".into(),
                (0, true) => "Nothing yet. There are older ones to look through.".into(),
                (1, _) => "One line".into(),
                (count, _) => format!("{count} lines"),
            });
            next.set(after);
        });
    };
    // An empty field shows the list alone again.
    on_change(move || {
        if text.with(|text| text.trim().is_empty()) {
            look(None);
        }
    });
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        look(None);
    };
    view! {
        <form class="inline" role="search" on:submit=submit>
            <TextField label="Search what was said" value=text required=false />
            <button class="button" type="submit" disabled=move || busy.get()>
                "Search"
            </button>
        </form>
        <p role="status">{move || said.get()}</p>
        <Show when=move || hits.with(|hits| !hits.is_empty())>
            <ul role="list" class="rows" aria-label="Found">
                <For each=move || hits.get() key=|hit: &Hit| hit.line.id.clone() let(hit)>
                    {
                        let link = Route::Transcript(hit.transcript.id.clone()).to_string();
                        let line = hit.line;
                        view! {
                            <li>
                                <a href=link>{move || title(&hit.transcript)}</a>
                                <p>
                                    <span class="hint">
                                        {format!("{} {}: ", at(line.start_ms), line.name)}
                                    </span>
                                    {line.text}
                                </p>
                            </li>
                        }
                    }
                </For>
            </ul>
        </Show>
        <Show when=move || next.with(Option::is_some)>
            <button
                class="button"
                type="button"
                disabled=move || busy.get()
                on:click=move |_| look(next.get_untracked())
            >
                "Look through older ones"
            </button>
        </Show>
    }
    .into_any()
}
