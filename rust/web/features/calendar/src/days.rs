//! The days themselves: hours beside each other, a month, or a list.
use crate::face::{FIRST, Face};
use aulora_client_connections::{
    calendar::{Key, SHORTEST, View},
    day::{Date, FULL, clock, local},
    words::count,
};
use aulora_web_connections::offset;
use aulora_web_ui::{For, Show, empty, icon, icons, once_drawn};
use leptos::{
    ev::{KeyboardEvent, MouseEvent},
    html,
    prelude::*,
};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

/// How many entries a day of a month shows.
const FEW: usize = 3;

/// One piece as it is drawn. A piece with the same parts keeps its button, and the focus.
#[derive(Clone)]
struct Shown {
    key: Key,
    /// All of it, for a screen reader.
    words: String,
    text: String,
    color: String,
    declined: bool,
    /// It began on an earlier day.
    before: bool,
    from: u16,
    to: u16,
    column: u16,
    columns: u16,
}

/// Which pieces of a day. Tracks what they are made of.
#[derive(Clone, Copy)]
enum Which {
    Whole,
    Timed,
    All,
    Few,
}

fn pieces(face: Face, date: Date, which: Which) -> Vec<Shown> {
    let today = face.today.get();
    let entries = face.entries.get();
    let found = face.plans.with(|plans| {
        let plan = plans.iter().find(|plan| plan.date == date)?;
        Some(match which {
            Which::Whole => plan.whole.clone(),
            Which::Timed => plan.timed.clone(),
            Which::All => plan.pieces().copied().collect(),
            Which::Few => plan.pieces().take(FEW).copied().collect(),
        })
    });
    let shown = found.unwrap_or_default().into_iter().filter_map(|piece| {
        let entry = entries.get(piece.entry)?;
        let words = entry.words(today, &offset);
        let mut text = entry.title.clone();
        if piece.to > 0 && !piece.before {
            text = format!("{} {text}", clock(piece.from));
        }
        // It comes from Google, and nothing but a color belongs into a style.
        let color = entry.color.clone().filter(|color| {
            let digits = color.strip_prefix('#').unwrap_or_default();
            digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
        });
        let own = match entry.meeting {
            Some(_) => "var(--secondary)",
            None => "var(--accent)",
        };
        Some(Shown {
            key: entry.key.clone(),
            words,
            text,
            color: color.unwrap_or_else(|| own.into()),
            declined: entry.declined,
            before: piece.before,
            from: piece.from,
            to: piece.to,
            column: piece.column,
            columns: piece.columns,
        })
    });
    shown.collect()
}

fn is_same(one: &Shown) -> impl std::hash::Hash + use<> {
    let place = (one.from, one.to, one.column, one.columns);
    (one.key.mark(), one.words.clone(), one.color.clone(), place)
}

fn button(face: Face, one: Shown) -> AnyView {
    let key = one.key;
    view! {
        <button
            class=if one.declined { "entry declined" } else { "entry" }
            type="button"
            aria-haspopup="dialog"
            aria-label=one.words.clone()
            title=one.words
            style=("--label", one.color)
            on:click=move |_| face.open(key.clone())
        >
            {one.before.then(|| icon(icons::LEFT))} {one.text}
        </button>
    }
    .into_any()
}

fn list(face: Face, date: Date, which: Which, class: &'static str) -> AnyView {
    view! {
        <ul role="list" class=class>
            <For each=move || pieces(face, date, which) key=is_same let(one)>
                <li>{button(face, one)}</li>
            </For>
        </ul>
    }
    .into_any()
}

/// The name of a day, which opens it. The arrow keys go from one to the next, so only the
/// chosen one is on the way of the Tab key.
fn heading(face: Face, date: Date, text: String) -> AnyView {
    let many = move || {
        face.plans.with(|plans| {
            let plan = plans.iter().find(|plan| plan.date == date);
            plan.map_or(0, |plan| plan.pieces().count())
        })
    };
    let words = move || {
        let what = match many() {
            0 => "nothing".into(),
            many => count(many as u64, "entry", "entries"),
        };
        format!("{}, {what}", date.long(face.today.get()))
    };
    let chosen = move || face.on.get() == date;
    view! {
        <h2>
            <button
                class="day-name"
                type="button"
                data-day=date.to_string()
                aria-label=words
                aria-current=move || (face.today.get() == date).then_some("date")
                tabindex=move || if chosen() { "0" } else { "-1" }
                on:click=move |_| {
                    face.on.set(date);
                    face.view.set(View::Day);
                }
            >
                {text}
            </button>
        </h2>
    }
    .into_any()
}

/// The days of the view, as a list of its own.
fn dates(face: Face) -> Vec<Date> {
    face.plans
        .with(|plans| plans.iter().map(|plan| plan.date).collect())
}

fn part(minutes: u16) -> String {
    format!("calc(100% * {minutes} / {FULL})")
}

/// `begin` writes a new event at a time that somebody clicked, if they may.
fn hours(face: Face, begin: Callback<(Date, u16)>) -> AnyView {
    let labels = (1..24).map(|hour| {
        view! { <span style:top=part(hour * 60)>{clock(hour * 60)}</span> }
    });
    let labels = labels.collect_view();
    let timed = move |one: Shown| {
        let long = one.to.saturating_sub(one.from).max(SHORTEST);
        let (top, height) = (part(one.from), part(long.min(FULL - one.from.min(FULL))));
        let (column, columns) = (one.column, one.columns);
        view! {
            <li
                style:top=top
                style:height=height
                style:left=format!("calc(100% * {column} / {columns})")
                style:width=format!("calc(100% / {columns})")
            >
                {button(face, one)}
            </li>
        }
    };
    let column = move |date: Date| {
        // Not for the keyboard, which has the button for a new event.
        let press = move |event: MouseEvent| {
            let Some(there) = event
                .current_target()
                .and_then(|there| there.dyn_into::<HtmlElement>().ok())
            else {
                return;
            };
            if event.target() != event.current_target() || there.client_height() < 1 {
                return;
            }
            let half = event.offset_y().max(0) * 48 / there.client_height();
            begin.run((date, half.min(47) as u16 * 30));
        };
        let (_, _, day) = date.parts();
        let name: String = date.weekday_name().chars().take(3).collect();
        let now = move || {
            let (day, minutes) = local(face.now.get(), &offset);
            (day == date).then(|| view! { <div class="now-line" style:top=part(minutes)></div> })
        };
        view! {
            <div class="date">
                {heading(face, date, format!("{name} {day}"))}
                {list(face, date, Which::Whole, "whole")} <div class="timed">
                    <ul role="list" on:click=press>
                        <For
                            each=move || pieces(face, date, Which::Timed)
                            key=is_same
                            let(one)
                        >
                            {timed(one)}
                        </For>
                    </ul>
                    {now}
                </div>
            </div>
        }
    };
    let node = NodeRef::<html::Div>::new();
    // The night is seldom what someone wants to see first.
    Effect::new(move |_| {
        if node.get().is_some() {
            once_drawn(move || {
                if let Some(node) = node.try_get_untracked().flatten() {
                    node.set_scroll_top(node.scroll_height() * 7 / 24);
                }
            });
        }
    });
    view! {
        <div class="hours" node_ref=node>
            <div class="clocks" aria-hidden="true">
                <div>{labels}</div>
            </div>
            <For each=move || dates(face) key=|date| *date let(date)>
                {column(date)}
            </For>
        </div>
    }
    .into_any()
}

fn month(face: Face) -> AnyView {
    let rest = move |date: Date| {
        face.plans.with(|plans| {
            let plan = plans.iter().find(|plan| plan.date == date);
            plan.map_or(0, |plan| plan.pieces().count())
                .saturating_sub(FEW)
        })
    };
    let own = move |date: Date| date.month_start() == face.on.get().month_start();
    let names = move || {
        let week = dates(face).into_iter().take(7);
        week.map(|date| {
            let name: String = date.weekday_name().chars().take(3).collect();
            view! { <span>{name}</span> }
        })
        .collect_view()
    };
    view! {
        <div class="month">
            <div class="weekdays" aria-hidden="true">
                {names}
            </div>
            <For each=move || dates(face) key=|date| *date let(date)>
                <div class="date" class:other=move || !own(date)>
                    {heading(face, date, date.parts().2.to_string())}
                    {list(face, date, Which::Few, "stack")}
                    <Show when=move || { rest(date) > 0 }>
                        <p class="hint">{move || format!("{} more", rest(date))}</p>
                    </Show>
                </div>
            </For>
        </div>
    }
    .into_any()
}

fn agenda(face: Face) -> AnyView {
    let some = move || {
        face.plans.with(|plans| {
            let some = plans.iter().filter(|plan| !plan.is_empty());
            some.map(|plan| plan.date).collect::<Vec<_>>()
        })
    };
    view! {
        <div class="agenda">
            <Show when=move || some().is_empty()>
                {empty(icons::CALENDAR, "Nothing is planned in these days.")}
            </Show>
            <For each=some key=|date| *date let(date)>
                <section class="stack">
                    <h2>{move || date.near(face.today.get())}</h2>
                    {list(face, date, Which::All, "stack")}
                </section>
            </For>
        </div>
    }
    .into_any()
}

/// A day and a week are drawn in the same way, so going from one to the other keeps the
/// place in the day.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Hours,
    Month,
    Agenda,
}

pub fn days(face: Face, begin: Callback<(Date, u16)>) -> AnyView {
    let node = NodeRef::<html::Div>::new();
    let keys = move |event: KeyboardEvent| {
        let other = event.ctrl_key() || event.alt_key() || event.meta_key() || event.shift_key();
        let target = event.target().and_then(|to| to.dyn_into::<Element>().ok());
        if other || !target.is_some_and(|target| target.has_attribute("data-day")) {
            return;
        }
        let (on, view) = (face.on.get_untracked(), face.view.get_untracked());
        let to = match event.key().as_str() {
            "ArrowLeft" => on.plus(-1),
            "ArrowRight" => on.plus(1),
            "ArrowUp" => on.plus(-7),
            "ArrowDown" => on.plus(7),
            "Home" => on.week_start(FIRST),
            "End" => on.week_start(FIRST).plus(6),
            "PageUp" => view.step(on, -1),
            "PageDown" => view.step(on, 1),
            _ => return,
        };
        event.prevent_default();
        face.on.set(to);
        once_drawn(move || {
            let node = node.try_get_untracked().flatten();
            let day = node.and_then(|node| {
                let day = node.query_selector(&format!("[data-day=\"{to}\"]"));
                day.ok()??.dyn_into::<HtmlElement>().ok()
            });
            if let Some(day) = day {
                let _ = day.focus();
            }
        });
    };
    let kind = Memo::new(move |_| match face.view.get() {
        View::Day | View::Week => Kind::Hours,
        View::Month => Kind::Month,
        View::Agenda => Kind::Agenda,
    });
    view! {
        <div
            class="days"
            node_ref=node
            role="group"
            aria-label="Days. The arrow keys go from day to day, Enter opens one."
            on:keydown=keys
        >
            {move || {
                let kind = kind.get();
                untrack(|| match kind {
                    Kind::Hours => hours(face, begin),
                    Kind::Month => month(face),
                    Kind::Agenda => agenda(face),
                })
            }}
        </div>
    }
    .into_any()
}
