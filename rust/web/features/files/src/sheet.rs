//! The tables of a workbook or a CSV file, to read. What reads them from the server is in
//! `paper`, and nobody opens a table and a document at once, so each is a part of its own.
use crate::paper::{Held, Paper, look};
use aulora_client_edit::{
    look::{Table, TableCell, letters, name_of, tables, words},
    region::Region,
};
use aulora_web_shell::Shell;
use aulora_web_ui::{For, Grid, GridCell, Show};
use leptos::prelude::*;
use std::sync::Arc;

/// More rows and columns of a sheet than these aren't drawn. A browser has no page of any
/// height, and the last rows of a longer one couldn't be reached.
const MOST_ROWS: usize = 20_000;
const MOST_COLUMNS: usize = 200;

/// What a cell shows, and what there is to say about it.
fn shown(cell: &TableCell) -> GridCell {
    GridCell {
        text: cell.shown.clone(),
        class: look(cell.marks),
        note: cell.note.clone(),
    }
}

/// All of a cell, also what has no room in it.
fn told(table: &Table, (row, column): (usize, usize)) -> String {
    let name = name_of(row, column);
    let Some(cell) = table.get(row, column).filter(|cell| !cell.shown.is_empty()) else {
        return format!("{name} is empty");
    };
    let mut text = format!("{name}: {}", cell.shown);
    let held = cell.holds.as_ref().map(words);
    if let Some(held) = held.filter(|held| *held != cell.shown) {
        text = format!("{text} · {held}");
    }
    if let Some(note) = &cell.note {
        text = format!("{text} · {note}");
    }
    text
}

/// The tables of one version.
#[derive(Clone)]
struct Tables {
    version: u32,
    all: Arc<Vec<Table>>,
}

impl PartialEq for Tables {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
    }
}

/// Draws the tables of the file that is in the context.
pub fn sheet(_: Shell) -> AnyView {
    let Some(paper) = use_context::<Paper>() else {
        return ().into_any();
    };
    let held = Memo::new(move |_| {
        let version = paper.version.get();
        let all = paper.held.with_untracked(|held| match held.as_deref() {
            // Nobody asks the browser for its region yet, so numbers have a point.
            Some(Held::Tables(content)) => tables(content, Region::default()),
            _ => vec![],
        });
        let all = Arc::new(all);
        Tables { version, all }
    });
    let chosen = RwSignal::new(0_usize);
    let at = RwSignal::new((0, 0));
    // The table that is on screen.
    fn with<T>(held: &Tables, chosen: usize, read: impl FnOnce(&Table) -> T) -> Option<T> {
        let last = held.all.len().checked_sub(1)?;
        held.all.get(chosen.min(last)).map(read)
    }
    let names = Memo::new(move |_| {
        held.with(|held| {
            let names = held.all.iter().map(|table| table.name.clone());
            names.collect::<Vec<_>>()
        })
    });
    let size = Memo::new(move |_| {
        let size = |table: &Table| (table.rows.min(MOST_ROWS), table.columns.min(MOST_COLUMNS));
        let size = held.with(|held| with(held, chosen.get(), size));
        size.unwrap_or_default()
    });
    let cut = Memo::new(move |_| {
        let cut = |table: &Table| table.rows > MOST_ROWS || table.columns > MOST_COLUMNS;
        held.with(|held| with(held, chosen.get(), cut)) == Some(true)
    });
    let version = Signal::derive(move || {
        // Another sheet is another table, and there are far fewer of them than this.
        held.with(|held| held.version).wrapping_mul(1 << 12) + chosen.get() as u32
    });
    let cell = Callback::new(move |(row, column): (usize, usize)| {
        let cell = |table: &Table| table.get(row, column).map(|cell| shown(&cell));
        let cell = held.with_untracked(|held| with(held, chosen.get_untracked(), cell));
        cell.flatten().unwrap_or_default()
    });
    let label = Signal::derive(move || {
        let name = names.with(|names| names.get(chosen.get()).cloned());
        match name.filter(|name| !name.is_empty()) {
            Some(name) => format!("Table {name}"),
            None => "Table".into(),
        }
    });
    let all = move || held.with(|held| with(held, chosen.get(), |table| told(table, at.get())));
    let choose = move |(place, name): (usize, String)| {
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (chosen.get() == place).to_string()
                on:click=move |_| {
                    at.set((0, 0));
                    chosen.set(place);
                }
            >
                {name}
            </button>
        }
    };
    let several = Memo::new(move |_| names.with(Vec::len) > 1);
    let filled = Memo::new(move |_| size.get().0 > 0);
    view! {
        <Show when=move || several.get()>
            <div class="actions" role="group" aria-label="Sheets">
                <For
                    each=move || names.get().into_iter().enumerate()
                    key=Clone::clone
                    children=choose
                />
            </div>
        </Show>
        <Show when=move || cut.get()>
            <p class="hint">
                {format!(
                    "This table has more than the {MOST_ROWS} rows and {MOST_COLUMNS} columns that \
                     are shown here. Save the file to see all of it.",
                )}
            </p>
        </Show>
        <Show
            when=move || filled.get()
            fallback=|| view! { <p class="hint">"There is nothing in it."</p> }
        >
            <p class="cell-said">{all}</p>
            <Grid label size version table=chosen head=letters cell at />
        </Show>
    }
    .into_any()
}
