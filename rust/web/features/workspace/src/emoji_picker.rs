//! Every emoji, to search and to choose from. With the list, it is a part of the
//! client that comes later.
//!
//! The focus stays in the search field. The arrow keys move a mark over the emojis,
//! and a screen reader follows it. Only the rows on screen are drawn.
use crate::emoji::{List, Wish, emojis};
use aulora_client_emoji::{
    Key, Move, Picker, Row, Section, Support, Tone, find, shortcode, spoken,
};
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{Dialog, For, fresh_id, icon, icons, once_drawn};
use leptos::{
    ev::{KeyboardEvent, MouseEvent},
    html,
    prelude::*,
    task::spawn_local,
};
use std::{cell::OnceCell, time::Duration};
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, Element, HtmlCanvasElement};

const COLUMNS: usize = 8;
/// Of one row, as in the styles.
const ROW: &str = "2.5rem";
/// How many rows can be seen, with the one that is cut off.
const SHOWN: usize = 8;
/// Drawn beyond each edge.
const BEYOND: usize = 4;
/// The last letter of a word is typed by then.
const SAID: Duration = Duration::from_millis(400);
/// A hand shows its tone best.
const HAND: &str = "✋";
const NOTICES: [&str; 2] = [
    include_str!("../../../../crates/client-emoji/licenses/UNICODE.txt"),
    include_str!("../../../../crates/client-emoji/licenses/GEMOJI.txt"),
];

thread_local! {
    static SUPPORT: OnceCell<Support> = const { OnceCell::new() };
}

/// What this browser can draw. An update of the system can change it, so it is asked
/// once for each page.
fn support() -> Support {
    SUPPORT.with(|support| support.get_or_init(|| probe().unwrap_or_default()).clone())
}

/// Whether two drawings of the same text, in black and in red, show a picture. Letters
/// and empty boxes take the color.
fn is_picture(black: &[u8], red: &[u8]) -> bool {
    let mut drawn = false;
    let (black, red) = (black.as_chunks::<4>().0, red.as_chunks::<4>().0);
    for (black, red) in black.iter().zip(red) {
        if black[3] < 128 {
            continue;
        }
        if red[0].abs_diff(black[0]) > 96 {
            return false;
        }
        drawn = true;
    }
    drawn
}

/// Nothing if the browser doesn't let a page read what it draws.
fn probe() -> Option<Support> {
    const SIDE: u32 = 32;
    let canvas: HtmlCanvasElement = document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(SIDE);
    canvas.set_height(SIDE);
    let pen: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    pen.set_font("20px sans-serif");
    pen.set_text_baseline("top");
    let side = f64::from(SIDE);
    let colored = |text: &str, color: &str| {
        pen.clear_rect(0., 0., side, side);
        pen.set_fill_style_str(color);
        pen.fill_text(text, 2., 4.).ok()?;
        Some(pen.get_image_data(0., 0., side, side).ok()?.data().0)
    };
    let width = |text: &str| Some(pen.measure_text(text).ok()?.width());
    let one = width("😀")?;
    let draws = |text: &str| {
        // Several beside each other are one that it doesn't know.
        width(text).is_some_and(|width| width < one * 1.3)
            && colored(text, "#000")
                .zip(colored(text, "#f00"))
                .is_some_and(|(black, red)| is_picture(&black, &red))
    };
    draws("😀").then(|| Support::probe(draws))
}

fn suggest(query: &str, most: usize, tone: Option<Tone>) -> Vec<(String, String)> {
    let support = support();
    let found = shortcode::suggest(query, &support, most).into_iter();
    let found = found.map(|emoji| {
        let tone = tone.filter(|_| support.draws_tones(emoji));
        (emoji.with(tone), format!(":{}:", emoji.code()))
    });
    found.collect()
}

/// Gives the rest of the client what needs the list.
pub fn emoji_list(_: Shell) -> AnyView {
    let list = emojis().list;
    if list.with_untracked(Option::is_none) {
        list.set(Some(List {
            suggest,
            closed: shortcode::closed,
            spoken,
        }));
    }
    ().into_any()
}

/// Draws the dialog for [`EmojiPicker`](crate::EmojiPicker()).
pub fn emoji_picker(shell: Shell) -> AnyView {
    let wish = expect_context::<Wish>();
    let _ = emoji_list(shell);
    view! {
        <Dialog open=wish.open title="Choose an emoji">
            <Choices wish />
        </Dialog>
    }
    .into_any()
}

/// The position of the marked emoji among all of them.
fn marked(picker: &Picker) -> Option<usize> {
    let place = picker.place()?;
    match picker.rows().get(place.row)? {
        Row::Cells(cells) => Some(cells.start + place.column),
        Row::Heading(_) => None,
    }
}

fn is_touch() -> bool {
    let coarse = window().match_media("(pointer: coarse)").ok().flatten();
    coarse.is_some_and(|coarse| coarse.matches())
}

#[component]
fn Choices(wish: Wish) -> impl IntoView {
    let recent = emojis().recent();
    let tone = RwSignal::new(recent.tone);
    let picker = StoredValue::new(Picker::new(&recent, support(), COLUMNS));
    // Changes with the rows.
    let filled = RwSignal::new(0_u32);
    let at = RwSignal::new(picker.with_value(marked));
    let query = RwSignal::new(String::new());
    // Whether the arrow keys move in the emojis, and not in the field.
    let inside = RwSignal::new(false);
    let first = RwSignal::new(0_usize);
    let said = RwSignal::new(String::new());
    let round = StoredValue::new(0_u32);
    let frame = NodeRef::<html::Div>::new();
    let whole = NodeRef::<html::Div>::new();

    let height = move || {
        let rows = picker.try_with_value(|picker| picker.rows().len())?;
        let whole = whole.try_get_untracked().flatten()?;
        let height = f64::from(whole.offset_height()) / rows.max(1) as f64;
        (height > 0.).then_some(height)
    };
    let scrolled = move || {
        let frame = frame.try_get_untracked().flatten();
        let (Some(frame), Some(height)) = (frame, height()) else {
            return;
        };
        let row = (f64::from(frame.scroll_top()) / height) as usize;
        if first.get_untracked() != row {
            first.set(row);
        }
    };
    let scroll_to = move |top: f64| {
        if let Some(frame) = frame.try_get_untracked().flatten() {
            frame.set_scroll_top(top as i32);
            // The browser tells of it only with the next frame.
            scrolled();
        }
    };
    let show = move |row: usize| {
        let frame = frame.try_get_untracked().flatten();
        let (Some(frame), Some(height)) = (frame, height()) else {
            return;
        };
        let above = row.checked_sub(1);
        let heading = picker.with_value(|picker| {
            let above = above.and_then(|above| picker.rows().get(above));
            matches!(above, Some(Row::Heading(_)))
        });
        let start = (row - usize::from(heading)) as f64 * height;
        let end = (row + 1) as f64 * height;
        let (top, view) = (
            f64::from(frame.scroll_top()),
            f64::from(frame.client_height()),
        );
        if start < top {
            scroll_to(start);
        } else if end > top + view {
            scroll_to(end - view);
        }
    };
    let mark = move || {
        at.set(picker.with_value(marked));
    };
    let fill = move || {
        filled.update(|filled| *filled += 1);
        mark();
    };

    let search = move |text: String| {
        picker.update_value(|picker| picker.set_query(&text));
        query.set(text);
        inside.set(false);
        fill();
        first.set(0);
        once_drawn(move || scroll_to(0.));
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        spawn_local(async move {
            pause(SAID).await;
            if round.try_get_value() == Some(own) {
                let found = picker.with_value(Picker::announcement);
                said.set(found.unwrap_or_default());
            }
        });
    };
    let choose = move |own: usize| {
        let text = picker.with_value(|picker| Some(picker.cells().get(own)?.text.clone()));
        let Some(text) = text else { return };
        emojis().used(&text);
        wish.open.set(false);
        // Closing the dialog gives the focus back first.
        once_drawn(move || {
            wish.choose.try_run(text);
        });
    };
    let searches = move || query.with(|query| !query.trim().is_empty());
    let active = Memo::new(move |_| at.get().filter(|_| inside.get() || searches()));
    let key = move |event: KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        let within = inside.get_untracked();
        let far = event.ctrl_key() || event.meta_key();
        let key = match event.key().as_str() {
            "Enter" => {
                event.prevent_default();
                if let Some(own) = active.get_untracked() {
                    choose(own);
                }
                return;
            }
            "ArrowDown" if !within && !untrack(searches) => {
                event.prevent_default();
                inside.set(true);
                if let Some(place) = picker.with_value(Picker::place) {
                    show(place.row);
                }
                return;
            }
            "ArrowDown" => Key::Down,
            "ArrowUp" if within => Key::Up,
            "ArrowLeft" if within => Key::Left,
            "ArrowRight" if within => Key::Right,
            "Home" if within && far => Key::First,
            "End" if within && far => Key::Last,
            "Home" if within => Key::Home,
            "End" if within => Key::End,
            "PageUp" if within => Key::PageUp(SHOWN - 2),
            "PageDown" if within => Key::PageDown(SHOWN - 2),
            _ => return,
        };
        event.prevent_default();
        let moved = picker.try_update_value(|picker| picker.press(key));
        match moved.flatten() {
            Some(Move::To(place)) => {
                inside.set(true);
                mark();
                show(place.row);
            }
            Some(Move::Leave) => inside.set(false),
            None => {}
        }
    };

    let list = StoredValue::new(fresh_id("emojis"));
    let option = move |own: usize| list.with_value(|list| format!("{list}-{own}"));
    let cell = move |own: usize, text: &str| {
        let name = spoken(text);
        view! {
            <span
                id=option(own)
                role="gridcell"
                data-at=own.to_string()
                data-tip=name.clone()
                aria-label=name
                aria-selected=move || (active.get() == Some(own)).to_string()
            >
                {text.to_owned()}
            </span>
        }
    };
    // The rows near the ones on screen: when they were made, their place, and which one
    // it is among those with emojis.
    let rows = move || {
        let filled = filled.get();
        let first = first.get().saturating_sub(BEYOND);
        picker.with_value(|picker| {
            let has_emojis = |row: &&Row| matches!(row, Row::Cells(_));
            let mut line = picker.rows().iter().take(first).filter(has_emojis).count();
            let near = picker.rows().iter().enumerate().skip(first);
            let near = near.take(SHOWN + 2 * BEYOND).map(|(place, row)| {
                line += usize::from(matches!(row, Row::Cells(_)));
                (filled, place, line)
            });
            near.collect::<Vec<_>>()
        })
    };
    let row = move |(_, place, line): (u32, usize, usize)| {
        let top = format!("calc({place} * {ROW})");
        picker.with_value(|picker| {
            Some(match picker.rows().get(place)? {
                Row::Heading(section) => view! {
                    <p class="heading" aria-hidden="true" style:top=top>
                        {section.name()}
                    </p>
                }
                .into_any(),
                Row::Cells(cells) => {
                    let all = cells.clone().zip(&picker.cells()[cells.clone()]);
                    let all = all.map(|(own, one)| cell(own, &one.text)).collect_view();
                    view! {
                        <div role="row" aria-rowindex=line.to_string() style:top=top>
                            {all}
                        </div>
                    }
                    .into_any()
                }
            })
        })
    };
    let count = move || {
        filled.track();
        picker.with_value(|picker| picker.rows().len())
    };
    let lines = move || {
        filled.track();
        picker.with_value(|picker| picker.place().map_or(0, |place| place.lines))
    };
    let clicked = move |event: MouseEvent| {
        let on = event.target().and_then(|on| on.dyn_into::<Element>().ok());
        let on = on.and_then(|on| on.closest("[data-at]").ok().flatten());
        let own = on.and_then(|on| on.get_attribute("data-at"));
        if let Some(own) = own.and_then(|own| own.parse().ok()) {
            choose(own);
        }
    };

    let current = Memo::new(move |_| {
        filled.track();
        // The row at the edge can be hidden all but a line of it.
        let row = first.get() + 1;
        picker.with_value(|picker| picker.section_of(row))
    });
    let sections = picker.with_value(Picker::sections);
    let section = move |(section, _): (Section, usize)| {
        let go = move |_| {
            if untrack(searches) {
                search(String::new());
            }
            picker.update_value(|picker| {
                picker.jump(section);
            });
            mark();
            once_drawn(move || {
                let sections = picker.try_with_value(Picker::sections).unwrap_or_default();
                let row = sections.into_iter().find(|(own, _)| *own == section);
                if let (Some((_, row)), Some(height)) = (row, height()) {
                    scroll_to(row as f64 * height);
                }
            });
        };
        view! {
            <button
                class="icon-button"
                type="button"
                aria-label=section.name()
                data-tip=section.name()
                aria-pressed=move || (current.get() == Some(section)).to_string()
                on:click=go
            >
                {match section {
                    Section::Group(group) => group.sample().into_any(),
                    _ => icon(icons::CLOCK),
                }}
            </button>
        }
    };
    let strip = view! {
        <div class="emoji-strip" role="group" aria-label="Groups">
            {sections.into_iter().map(section).collect_view()}
        </div>
    };
    let input = view! {
        <div class="field">
            <input
                type="text"
                role="combobox"
                autocomplete="off"
                aria-label="Search emojis"
                placeholder="Search"
                aria-expanded="true"
                aria-haspopup="grid"
                aria-autocomplete="list"
                aria-controls=list.get_value()
                aria-activedescendant=move || active.get().map(option)
                prop:value=move || query.get()
                on:input=move |event| search(event_target_value(&event))
                on:keydown=key
            />
        </div>
    };
    // The first one gets the focus. In a field, that would bring up a phone's keyboard.
    let head = if is_touch() {
        view! { {strip} {input} }.into_any()
    } else {
        view! { {input} {strip} }.into_any()
    };

    let toned = move |own: Option<Tone>| {
        let hand = find(HAND).map(|hand| hand.emoji.with(own));
        let name = own.map_or_else(
            || "No skin tone".to_owned(),
            |own| format!("{} skin tone", own.name()),
        );
        let change = move |_| {
            tone.set(own);
            emojis().set_tone(own);
            picker.update_value(|picker| picker.set_tone(own));
            fill();
        };
        view! {
            <button
                class="icon-button"
                type="button"
                data-tip=name.clone()
                aria-label=name
                aria-pressed=move || (tone.get() == own).to_string()
                on:click=change
            >
                {hand}
            </button>
        }
    };
    let has_tones = find(HAND).is_some_and(|hand| support().draws_tones(hand.emoji));
    let tones = has_tones.then(|| {
        let all = std::iter::once(None).chain(Tone::ALL.map(Some));
        view! {
            <div class="emoji-strip" role="group" aria-label="Skin tone">
                {all.map(toned).collect_view()}
            </div>
        }
    });
    view! {
        {head}
        <div
            class="emoji-grid"
            role="grid"
            tabindex="-1"
            id=list.get_value()
            aria-label="Emojis"
            aria-colcount=COLUMNS.to_string()
            aria-rowcount=move || lines().to_string()
            node_ref=frame
            on:scroll=move |_| scrolled()
            // The field keeps the focus.
            on:mousedown=move |event| event.prevent_default()
            on:click=clicked
        >
            <div
                role="presentation"
                node_ref=whole
                style:height=move || format!("calc({} * {ROW})", count())
            >
                <For each=rows key=|row| *row children=row />
            </div>
        </div>
        <p class="hint" role="status">
            {move || said.get()}
        </p>
        {tones}
        <details class="hint">
            <summary>"Where names and codes come from"</summary>
            {NOTICES
                .map(|notice| {
                    view! { <p class="notice-text">{notice}</p> }
                })
                .collect_view()}
        </details>
    }
}
