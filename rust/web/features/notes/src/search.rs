//! Finding notes by their words. The server looks at some notes for each page.
use crate::shelf::Shelf;
use aulora_api::{
    access::Cursor,
    notes::{NoteHit, SearchNotes},
};
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, Show, TextField};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub fn Search(open: RwSignal<bool>, shelf: Shelf) -> impl IntoView {
    let shell = shelf.shell;
    let text = RwSignal::new(String::new());
    let asked = RwSignal::new(None::<String>);
    let hits = RwSignal::new(Vec::<NoteHit>::new());
    let next = RwSignal::new(None::<Cursor>);
    let scanned = RwSignal::new(0_usize);
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let round = StoredValue::new(0_u32);
    // Nothing that was found stays for somebody who may not see the notes any more, and no answer
    // that is still on its way counts.
    Effect::new(move |_| {
        if shelf.closed.get() {
            round.update_value(|round| *round += 1);
            busy.set(false);
            hits.set(vec![]);
            asked.set(None);
            next.set(None);
            scanned.set(0);
            problem.set(None);
        }
    });
    let load = move |text: String, before: Option<Cursor>| {
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        let first = before.is_none();
        busy.set(true);
        problem.set(None);
        spawn_local(async move {
            let question = SearchNotes {
                text: text.clone(),
                before,
            };
            let found = shell.http().ask(&question).await;
            // Something else was asked, or the view is gone.
            if round.try_get_value() != Some(own) {
                return;
            }
            busy.set(false);
            match found {
                Ok(page) => {
                    asked.set(Some(text));
                    next.set(page.next);
                    scanned.update(|n| *n = page.scanned + if first { 0 } else { *n });
                    hits.update(|hits| {
                        if first {
                            hits.clear();
                        }
                        hits.extend(page.hits);
                        // The best of all pages first.
                        hits.sort_by_key(|hit| std::cmp::Reverse((hit.score, hit.updated_at)));
                    });
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    let search = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = text.get_untracked().trim().to_owned();
        if !text.is_empty() {
            load(text, None);
        }
    };
    let state = move || {
        if busy.get() {
            return "Searching…".to_owned();
        }
        if asked.with(Option::is_none) {
            return String::new();
        }
        let found = match hits.with(Vec::len) {
            0 => "No note was found".to_owned(),
            1 => "One note was found".into(),
            n => format!("{n} notes were found"),
        };
        if next.with(Option::is_some) {
            let scanned = scanned.get();
            format!("{found} in the {scanned} that changed last. Older ones haven't been searched.")
        } else {
            format!("{found}.")
        }
    };
    let row = move |hit: NoteHit| {
        view! {
            <li>
                <a
                    href=Route::Note(hit.id).to_string()
                    on:click=move |_| open.set(false)
                >
                    {hit.title}
                </a>
                {hit.archived.then(|| view! { " " <span class="tag">"Archived"</span> })}
                <p class="hint">{hit.snippet}</p>
            </li>
        }
    };
    view! {
        <Dialog open title="Search notes">
            <form role="search" on:submit=search>
                <TextField label="Words in a note" value=text />
                <button class="button primary" type="submit">
                    "Search"
                </button>
            </form>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <p class="hint" role="status">
                {state}
            </p>
            <ul role="list" class="rows" aria-label="Notes that were found">
                {move || hits.get().into_iter().map(row).collect_view()}
            </ul>
            <Show when=move || next.with(Option::is_some) && !busy.get()>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        if let Some(text) = asked.get_untracked() {
                            load(text, next.get_untracked());
                        }
                    }
                >
                    "Search older notes"
                </button>
            </Show>
        </Dialog>
    }
}
