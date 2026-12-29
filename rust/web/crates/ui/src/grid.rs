//! A table of any size. Only the cells near its viewport are in the page.
//!
//! All rows are equally high and all columns equally wide, so the place of a cell follows from
//! its number. The focus stays on the grid, which names the cell that someone is at. So a cell
//! that is scrolled away takes no focus with it.
use crate::{For, fresh_id, once_drawn};
use leptos::{
    ev::{KeyboardEvent, MouseEvent, resize},
    html::Div,
    prelude::*,
};
use std::ops::Range;
use wasm_bindgen::JsCast;
use web_sys::Element;

/// In rem, as in the sheet: a row, a column, and the column with the numbers of the rows.
const ROW: usize = 2;
const COLUMN: usize = 9;
const NUMBERS: usize = 4;
/// Drawn beyond what is in view. The cells change only after so many rows or columns.
const ROWS: usize = 8;
const COLUMNS: usize = 2;
/// Until the size of the viewport is known.
const FIRST: Part = Part {
    rows: 0..32,
    columns: 0..12,
};

/// What stands in a cell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridCell {
    pub text: String,
    /// How it looks, as classes.
    pub class: String,
    /// More about it. A mark shows that there is something, and a screen reader says it.
    pub note: Option<String>,
}

/// The cells that are drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    rows: Range<usize>,
    columns: Range<usize>,
}

/// Those of `count` that are between `from` and `to`, with some more on both sides.
fn near(from: f64, to: f64, each: f64, count: usize, beyond: usize) -> Range<usize> {
    let first = (from / each) as usize / beyond * beyond;
    let last = ((to / each) as usize / beyond + 2) * beyond;
    first.saturating_sub(beyond).min(count)..last.min(count)
}

/// How far to scroll so that `start..end` is in view. `before` is covered by the heads.
fn reach(start: f64, end: f64, before: f64, at: f64, view: f64) -> f64 {
    if start - before < at {
        start - before
    } else if end > at + view {
        // The start matters more if not all of it has room.
        (end - view).min(start - before)
    } else {
        at
    }
}

/// `size` is how many rows and columns there are. `cell` says what is in one, and is asked again
/// for all of them when `version` changes. `at` is the cell that someone is at. `table` says which
/// table it is: with another one, that cell comes into view, and with a newer version of the same
/// one whoever reads it stays where they are.
#[component]
pub fn Grid(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] size: Signal<(usize, usize)>,
    #[prop(into)] version: Signal<u32>,
    #[prop(into)] table: Signal<usize>,
    head: fn(usize) -> String,
    cell: Callback<(usize, usize), GridCell>,
    at: RwSignal<(usize, usize)>,
) -> impl IntoView {
    let own = StoredValue::new(fresh_id("grid"));
    let frame = NodeRef::<Div>::new();
    let whole = NodeRef::<Div>::new();
    let part = RwSignal::new(FIRST);
    // The width and height of a cell and of the viewport, and what the viewport shows, in pixels.
    let measure = move || {
        let frame = frame.try_get_untracked().flatten()?;
        let whole = whole.try_get_untracked().flatten()?;
        let rows = size.try_get_untracked()?.0 + 1;
        let row = f64::from(whole.offset_height()) / rows as f64;
        // Nothing while the view is hidden.
        (row > 0. && frame.client_height() > 0).then(|| (frame, row, row / ROW as f64))
    };
    let look = move || {
        let Some((frame, row, rem)) = measure() else {
            return;
        };
        let (rows, columns) = size.get_untracked();
        let (top, left) = (
            f64::from(frame.scroll_top()),
            f64::from(frame.scroll_left()),
        );
        let (high, wide) = (
            f64::from(frame.client_height()),
            f64::from(frame.client_width()),
        );
        let now = Part {
            rows: near(top, top + high, row, rows, ROWS),
            columns: near(left, left + wide, rem * COLUMN as f64, columns, COLUMNS),
        };
        if part.get_untracked() != now {
            part.set(now);
        }
    };
    let show = move |(row, column): (usize, usize)| {
        let Some((frame, high, rem)) = measure() else {
            return;
        };
        let (wide, numbers) = (rem * COLUMN as f64, rem * NUMBERS as f64);
        let (start, before) = ((row + 1) as f64 * high, high);
        let (top, view) = (
            f64::from(frame.scroll_top()),
            f64::from(frame.client_height()),
        );
        frame.set_scroll_top(reach(start, start + high, before, top, view).round() as i32);
        let start = numbers + column as f64 * wide;
        let (left, view) = (
            f64::from(frame.scroll_left()),
            f64::from(frame.client_width()),
        );
        frame.set_scroll_left(reach(start, start + wide, numbers, left, view).round() as i32);
        // The browser tells of it only with the next frame.
        look();
    };
    Effect::new(move |before: Option<usize>| {
        // Whoever gives a memo needs it read, or nobody hears of it.
        size.with(|_| ());
        version.with(|_| ());
        let now = table.get();
        let is_other = before.is_some_and(|before| before != now);
        once_drawn(move || {
            if is_other && let Some(at) = at.try_get_untracked() {
                show(at);
            } else {
                look();
            }
        });
        now
    });
    let resized = window_event_listener(resize, move |_| look());
    on_cleanup(move || resized.remove());

    let keys = move |event: KeyboardEvent| {
        if event.alt_key() || event.shift_key() {
            return;
        }
        let far = event.ctrl_key() || event.meta_key();
        let (rows, columns) = size.get_untracked();
        let (Some(last), Some(end)) = (rows.checked_sub(1), columns.checked_sub(1)) else {
            return;
        };
        let (row, column) = at.get_untracked();
        let page = measure().map_or(1, |(frame, high, _)| {
            ((f64::from(frame.client_height()) / high) as usize).saturating_sub(2)
        });
        let to = match event.key().as_str() {
            "ArrowDown" if far => (last, column),
            "ArrowUp" if far => (0, column),
            "ArrowRight" if far => (row, end),
            "ArrowLeft" if far => (row, 0),
            "ArrowDown" => (row + 1, column),
            "ArrowUp" => (row.saturating_sub(1), column),
            "ArrowRight" => (row, column + 1),
            "ArrowLeft" => (row, column.saturating_sub(1)),
            "Home" if far => (0, 0),
            "End" if far => (last, end),
            "Home" => (row, 0),
            "End" => (row, end),
            "PageDown" => (row + page.max(1), column),
            "PageUp" => (row.saturating_sub(page.max(1)), column),
            _ => return,
        };
        event.prevent_default();
        let to = (to.0.min(last), to.1.min(end));
        at.set(to);
        show(to);
    };
    let clicked = move |event: MouseEvent| {
        let on = event.target().and_then(|on| on.dyn_into::<Element>().ok());
        let on = on.and_then(|on| on.closest("[data-at]").ok().flatten());
        let place = on.and_then(|on| on.get_attribute("data-at"));
        let place = place.as_deref().and_then(|place| place.split_once(' '));
        if let Some((row, column)) = place
            && let (Ok(row), Ok(column)) = (row.parse(), column.parse())
        {
            at.set((row, column));
        }
    };

    let name =
        move |(row, column): (usize, usize)| own.with_value(|own| format!("{own}-{row}-{column}"));
    let active = move || {
        let (row, column) = at.get();
        part.with(|part| part.rows.contains(&row) && part.columns.contains(&column))
            .then(|| name((row, column)))
    };
    let left = |column: usize| format!("{}rem", NUMBERS + column * COLUMN);
    let columns = Memo::new(move |_| part.with(|part| part.columns.clone()));
    let heads = move || {
        let head = |column: usize| {
            view! {
                <div
                    role="columnheader"
                    aria-colindex=(column + 2).to_string()
                    style:left=left(column)
                >
                    {head(column)}
                </div>
            }
        };
        columns.get().map(head).collect_view()
    };
    let drawn = move |place: (usize, usize)| {
        let GridCell { text, class, note } = cell.run(place);
        let more = note.map(|note| {
            view! {
                <span class="more-mark" aria-hidden="true">
                    "*"
                </span>
                <span class="spoken">{format!(". {note}")}</span>
            }
        });
        view! {
            <div
                role="gridcell"
                id=name(place)
                class=class
                data-at=format!("{} {}", place.0, place.1)
                aria-colindex=(place.1 + 2).to_string()
                aria-selected=move || (at.get() == place).to_string()
                style:left=left(place.1)
            >
                {text}
                {more}
            </div>
        }
    };
    let rows = move || {
        let version = version.get();
        part.with(|part| {
            let columns = part.columns.clone();
            let row = |row| (version, row, columns.start, columns.end);
            part.rows.clone().map(row).collect::<Vec<_>>()
        })
    };
    let row = move |(_, row, from, to): (u32, usize, usize, usize)| {
        view! {
            <div
                role="row"
                aria-rowindex=(row + 2).to_string()
                style:top=format!("{}rem", (row + 1) * ROW)
            >
                <div role="rowheader" aria-colindex="1">
                    {(row + 1).to_string()}
                </div>
                {(from..to).map(|column| drawn((row, column))).collect_view()}
            </div>
        }
    };
    view! {
        <div
            class="grid"
            role="grid"
            tabindex="0"
            id=own.get_value()
            aria-label=move || label.get()
            aria-readonly="true"
            aria-rowcount=move || (size.get().0 + 1).to_string()
            aria-colcount=move || (size.get().1 + 1).to_string()
            aria-activedescendant=active
            node_ref=frame
            on:scroll=move |_| look()
            on:keydown=keys
            on:click=clicked
        >
            <div
                role="presentation"
                node_ref=whole
                style:height=move || format!("{}rem", (size.get().0 + 1) * ROW)
                style:width=move || format!("{}rem", NUMBERS + size.get().1 * COLUMN)
            >
                <div role="row" class="grid-head" aria-rowindex="1">
                    <div role="columnheader" aria-colindex="1">
                        <span class="spoken">"Row"</span>
                    </div>
                    {heads}
                </div>
                <For each=rows key=|row| *row children=row />
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_near_is_drawn() {
        // 32 pixels each, 640 in view.
        let rows = |from: f64, count| near(from, from + 640., 32., count, 8);
        assert_eq!(rows(0., 20_000), 0..32);
        assert_eq!(rows(31., 20_000), 0..32);
        // The first in view is 1,000.
        let some = rows(32_000., 20_000);
        assert!(some.start <= 1_000 && some.end >= 1_020 && some.len() <= 48);
        assert_eq!(rows(0., 3), 0..3);
        assert_eq!(rows(0., 0), 0..0);
        // The table became shorter while it was scrolled.
        assert!(rows(32_000., 5).is_empty());
    }

    #[test]
    fn a_cell_comes_into_view_and_not_below_the_heads() {
        let to = |start: f64, at| reach(start, start + 32., 32., at, 320.);
        assert_eq!(to(64., 0.), 0., "it is in view already");
        assert_eq!(to(320., 0.), 32.);
        // It is hidden by the head, although it is inside the frame.
        assert_eq!(to(320., 300.), 288.);
        // A cell that is wider than the frame shows its beginning.
        assert_eq!(reach(100., 900., 32., 0., 320.), 68.);
    }
}
