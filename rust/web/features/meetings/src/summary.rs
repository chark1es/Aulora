//! The summary of a transcript: reading it, asking for one, and correcting it.
use crate::{model::on_change, transcript::Sheet};
use aulora_api::transcripts::{
    ActionItem, EditSummary, Highlight, Summarize, Summary, SummaryStatus, TranscriptDetail,
};
use aulora_client_calls::transcript::{corrected, goes_to, loses, summary as offer};
use aulora_web_identity::run;
use aulora_web_shell::failed;
use aulora_web_ui::{Confirm, Dialog, Show, TextArea, TextField};
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// Such as "Eli: write to the roofer".
fn task(item: &ActionItem) -> String {
    match &item.owner {
        Some(owner) => format!("{owner}: {}", item.text),
        None => item.text.clone(),
    }
}

fn list(title: &'static str, items: Vec<String>) -> Option<AnyView> {
    let items: Vec<AnyView> = items
        .into_iter()
        .map(|item| view! { <li>{item}</li> }.into_any())
        .collect();
    (!items.is_empty()).then(|| {
        view! {
            <h3>{title}</h3>
            <ul class="points">{items}</ul>
        }
        .into_any()
    })
}

fn shown(summary: Summary) -> AnyView {
    let tasks = summary.action_items.iter().map(task).collect();
    let highlights = summary.speaker_highlights.iter();
    let highlights = highlights.map(|one| format!("{}: {}", one.speaker, one.text));
    view! {
        <p class="bio">{summary.overview}</p>
        {list("Key points", summary.key_points)}
        {list("Decisions", summary.decisions)}
        {list("Tasks", tasks)}
        {list("Who said what", highlights.collect())}
    }
    .into_any()
}

pub fn section(sheet: Sheet) -> AnyView {
    let detail = sheet.detail;
    // For how long this page has seen one being written.
    let since = StoredValue::new(None::<u64>);
    let waited = RwSignal::new(0_i64);
    let look = move || {
        let pending = detail.with_untracked(|one| {
            let one = one.as_ref();
            one.is_some_and(|one| one.transcript.summary == SummaryStatus::Pending)
        });
        let now = sheet.shell.live().clock();
        if pending && since.get_value().is_none() {
            since.set_value(Some(now));
        } else if !pending {
            since.set_value(None);
        }
        let begun = since.get_value().unwrap_or(now);
        waited.set(now.saturating_sub(begun).cast_signed());
    };
    on_change(move || {
        detail.track();
        look();
    });
    let ticks = set_interval_with_handle(
        move || {
            if !since.is_disposed() {
                look();
            }
        },
        Duration::from_secs(30),
    );
    let ticks = ticks.ok();
    on_cleanup(move || {
        if let Some(ticks) = ticks {
            ticks.clear();
        }
    });
    let read = move |what: fn(&TranscriptDetail, i64) -> Option<String>| {
        let waited = waited.get();
        detail.with(|one| what(one.as_ref()?, waited))
    };
    let says = move || read(|one, waited| offer(one, waited).text.map(str::to_owned));
    let why = move || read(|one, _| one.summary_error.clone());
    let button = move || read(|one, waited| offer(one, waited).button.map(str::to_owned));
    let host = move || read(|one, _| one.summaries_go_to.clone()).unwrap_or_default();
    let summary = move || detail.with(|one| one.as_ref()?.summary.clone());
    let edits = move || {
        let may = |one: &TranscriptDetail| {
            one.transcript.can_edit && one.transcript.summary != SummaryStatus::Pending
        };
        summary().is_some() && detail.with(|one| one.as_ref().is_some_and(may))
    };
    let (asking, editing) = (RwSignal::new(false), RwSignal::new(false));
    // When the summary had been corrected last as somebody began to ask for a new one. The server
    // refuses that if there is a newer correction, also if it came while the question was open:
    // nobody has read it then.
    let seen = StoredValue::new(None::<i64>);
    let begin = move |_| {
        seen.set_value(detail.with_untracked(|one| one.as_ref()?.summary_edited_at));
        asking.set(true);
    };
    let ask = Callback::new(move |()| {
        let command = Summarize {
            transcript: sheet.id.get_value(),
            edited_at: seen.get_value(),
        };
        run(sheet.shell, command, move |()| sheet.ask());
    });
    view! {
        <h2>"Summary"</h2>
        {failed(sheet.shell, move || sheet.unread.get(), move || sheet.ask())}
        <p role="status">{says}</p>
        <Show when=move || why().is_some()>
            <p class="problem">{why}</p>
        </Show>
        {move || summary().map(shown)}
        <Show when=move || summary().is_some()>
            <p class="hint">"A machine wrote this summary, unless somebody has corrected it."</p>
        </Show>
        <div class="actions">
            <Show when=move || button().is_some()>
                <button class="button" type="button" on:click=begin>
                    {button}
                </button>
            </Show>
            <Show when=edits>
                <button class="button" type="button" on:click=move |_| editing.set(true)>
                    "Correct the summary"
                </button>
            </Show>
        </div>
        <Confirm
            open=asking
            title="Write a summary?"
            text=Signal::derive(move || {
                let lost = read(|one, _| loses(one).map(|lost| format!("{lost} ")));
                format!("{}{}", lost.unwrap_or_default(), goes_to(&host()))
            })
            action="Send it"
            on_yes=ask
        />
        <Dialog open=editing title="Correct the summary">
            {detail
                .get_untracked()
                .and_then(|one| one.summary)
                .map(|summary| form(sheet, summary, editing))}
        </Dialog>
    }
    .into_any()
}

fn joined(items: &[String]) -> RwSignal<String> {
    RwSignal::new(items.join("\n"))
}

fn lines(text: RwSignal<String>) -> Vec<String> {
    text.with_untracked(|text| text.lines().map(str::to_owned).collect())
}

/// Two fields for each, and one empty row for another.
type Rows = Vec<(RwSignal<String>, RwSignal<String>)>;

fn rows(items: impl Iterator<Item = (String, String)>) -> Rows {
    let more = [(String::new(), String::new())];
    items
        .chain(more)
        .map(|(who, what)| (RwSignal::new(who), RwSignal::new(what)))
        .collect()
}

fn fields(rows: &Rows, who: &'static str, what: &'static str) -> Vec<AnyView> {
    let draw = |(name, text): &(RwSignal<String>, RwSignal<String>)| {
        view! {
            <div class="side-by-side">
                <TextField label=who value=*name required=false />
                <TextField label=what value=*text required=false />
            </div>
        }
        .into_any()
    };
    rows.iter().map(draw).collect()
}

const CHANGED: &str = "Somebody else has changed this summary meanwhile. Copy what you need and close \
                       this to see theirs, or save again to put yours in its place.";

fn form(sheet: Sheet, summary: Summary, editing: RwSignal<bool>) -> AnyView {
    let overview = RwSignal::new(summary.overview.clone());
    let (points, decisions) = (joined(&summary.key_points), joined(&summary.decisions));
    let tasks = summary.action_items.iter();
    let tasks = rows(tasks.map(|item| (item.owner.clone().unwrap_or_default(), item.text.clone())));
    let highlights = summary.speaker_highlights.iter();
    let highlights = rows(highlights.map(|one| (one.speaker.clone(), one.text.clone())));
    let (task_fields, highlight_fields) = (
        fields(&tasks, "Who", "Task"),
        fields(&highlights, "Speaker", "What they said"),
    );
    let kept = StoredValue::new((summary, tasks, highlights));
    // What stands in the fields now, and nothing once they are gone.
    let written = move || {
        kept.try_with_value(|(old, tasks, highlights)| {
            let read = |rows: &Rows| -> Vec<(String, String)> {
                let texts = rows.iter();
                texts
                    .map(|(who, what)| (who.get_untracked(), what.get_untracked()))
                    .collect()
            };
            let tasks = read(tasks).into_iter().map(|(who, text)| ActionItem {
                text,
                owner: Some(who),
            });
            let highlights = read(highlights).into_iter();
            Summary {
                overview: overview.get_untracked(),
                key_points: lines(points),
                decisions: lines(decisions),
                action_items: tasks.collect(),
                speaker_highlights: highlights
                    .map(|(speaker, text)| Highlight { speaker, text })
                    .collect(),
                ..old.clone()
            }
        })
    };
    let (busy, problem) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let now = sheet
            .detail
            .with_untracked(|one| one.as_ref()?.summary.clone());
        if let Some(now) = now
            && kept.with_value(|(seen, ..)| *seen != now)
        {
            kept.update_value(|(seen, ..)| *seen = now);
            return problem.set(Some(CHANGED.into()));
        }
        let Some(new) = written() else { return };
        let summary = match corrected(&new) {
            Ok(summary) => summary,
            Err(message) => return problem.set(Some(message)),
        };
        let command = EditSummary {
            transcript: sheet.id.get_value(),
            summary,
            before: Some(kept.with_value(|(seen, ..)| seen.clone())),
        };
        problem.set(None);
        busy.set(true);
        let live = sheet.shell.live();
        spawn_local(async move {
            let done = live.run(&command).await;
            busy.try_set(false);
            match done {
                Ok(()) => {
                    // They can have gone on writing meanwhile, or have closed this and opened it
                    // again.
                    let now = written().map(|now| corrected(&now));
                    if now.as_ref().and_then(|now| now.as_ref().ok()) == Some(&command.summary) {
                        editing.try_set(false);
                    }
                    // If it stays open, theirs begins with what was just saved.
                    kept.try_update_value(|(seen, ..)| *seen = command.summary);
                    sheet.ask();
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                    // It can be another one by now, and then this says so with the next click.
                    sheet.ask();
                }
            }
        });
    };
    view! {
        <form on:submit=submit>
            <TextArea label="Overview" value=overview />
            <TextArea label="Key points, one in each line" value=points />
            <TextArea label="Decisions, one in each line" value=decisions />
            <h3>"Tasks"</h3>
            {task_fields}
            <h3>"Who said what"</h3>
            {highlight_fields}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit" disabled=move || busy.get()>
                "Save"
            </button>
        </form>
    }
    .into_any()
}
