//! Everyone in the call, with their cameras and what is shared. Who stands where
//! is decided in `aulora-client-calls`. Here it is drawn, and each picture is asked
//! for in the size that it has on the screen.
use crate::{
    desk::{Desk, Picture, Size, begun, on_change},
    person::Manage,
    text,
};
use aulora_api::{Id, calls::Participant};
use aulora_client_calls::{
    devices::Switch,
    stage::{Kind, Pointer, Stage, Tile},
};
use aulora_web_ui::{For, Show, fresh_id};
use leptos::{ev::PointerEvent, html, prelude::*};
use web_sys::Element;

/// Draws nothing again if nothing is different.
fn change(stage: RwSignal<Stage>, act: impl FnOnce(&mut Stage)) {
    let old = stage.get_untracked();
    let mut new = old.clone();
    act(&mut new);
    if new != old {
        stage.set(new);
    }
}

/// The pointer does something, over the stage or beside it.
fn point(
    stage: RwSignal<Stage>,
    pointer: StoredValue<Pointer>,
    event: &PointerEvent,
    act: impl FnOnce(&mut Pointer) -> Option<bool>,
) {
    // A finger is over nothing.
    if event.pointer_type() != "mouse" {
        return;
    }
    if let Some(held) = pointer.try_update_value(act).flatten() {
        change(stage, |stage| stage.hold(held));
    }
}

/// What the stage gets from the page that it is on, through the context.
#[derive(Clone, Copy)]
pub struct Opened {
    pub call: StoredValue<Id>,
    /// Whether the page is the one on the screen.
    pub visible: Signal<bool>,
    /// What can be done about somebody is asked in the page's dialog.
    pub manage: Manage,
}

pub fn stage() -> AnyView {
    let (Some(desk), Some(opened)) = (begun(), use_context::<Opened>()) else {
        return ().into_any();
    };
    let id = opened.call;
    let stage = RwSignal::new(Stage::default());
    let me = desk.shell.user();
    on_change(move || {
        let call = desk.read(|session| id.with_value(|id| session.find(id).cloned()));
        if let (Some(call), Some(me)) = (call.flatten(), me.get()) {
            change(stage, |stage| stage.look(&call, &me));
        }
    });
    let pointer = StoredValue::new(Pointer::default());
    let moves = window_event_listener(leptos::ev::pointermove, move |event| {
        let at = (event.client_x(), event.client_y());
        point(stage, pointer, &event, |pointer| pointer.moves(at));
    });
    on_cleanup(move || moves.remove());
    let tiles = move || {
        stage.with(|stage| {
            let places = stage.places().iter();
            places.map(|place| place.tile.clone()).collect::<Vec<_>>()
        })
    };
    let people = move || {
        let count = desk.read(|session| session.call().map_or(0, |call| call.participants.len()));
        match count.unwrap_or_default() {
            1 => "Only you are here".to_owned(),
            count => format!("{count} people"),
        }
    };
    view! {
        <section class="stage" aria-label="Stage">
            // Always as high, so that the button moves nothing.
            <div class="stage-line">
                <p class="hint">{move || people()}</p>
                <Show when=move || stage.with(Stage::has_news)>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| change(stage, Stage::settle)
                    >
                        "Show who and what is new"
                    </button>
                </Show>
            </div>
            <ul
                role="list"
                class="seats"
                class:has-front=move || stage.with(|stage| stage.front().is_some())
                aria-label="In the call"
                on:pointerenter=move |event| point(stage, pointer, &event, Pointer::enters)
                on:pointerleave=move |event| point(stage, pointer, &event, Pointer::leaves)
            >
                <For each=tiles key=|tile| tile.clone() let(tile)>
                    {place(desk, stage, tile, opened)}
                </For>
            </ul>
        </section>
    }
    .into_any()
}

/// How large something is on the screen, in its real pixels.
fn size(element: &Element) -> Size {
    let area = element.get_bounding_client_rect();
    let window = window();
    let side = |side: Result<wasm_bindgen::JsValue, _>| {
        side.ok().and_then(|side| side.as_f64()).unwrap_or_default()
    };
    let (width, height) = (side(window.inner_width()), side(window.inner_height()));
    let is_seen =
        area.bottom() > 0.0 && area.right() > 0.0 && area.top() < height && area.left() < width;
    if !is_seen {
        return (0, 0);
    }
    let ratio = window.device_pixel_ratio();
    (
        (area.width() * ratio) as u32,
        (area.height() * ratio) as u32,
    )
}

fn place(desk: Desk, stage: RwSignal<Stage>, tile: Tile, opened: Opened) -> AnyView {
    let Opened {
        visible, manage, ..
    } = opened;
    let node = NodeRef::<html::Li>::new();
    let is_share = tile.kind == Kind::Share;
    let is_mine = untrack(|| desk.is_me(&tile.identity));
    let picture: Picture = if is_mine {
        (String::new(), false)
    } else {
        (tile.identity.clone(), is_share)
    };
    let tile = StoredValue::new(tile);
    let picture = StoredValue::new(picture);
    let is = move |what: fn(&Stage, &Tile) -> bool| {
        stage.with(|stage| tile.with_value(|tile| what(stage, tile)))
    };
    let is_left = move || is(Stage::is_left);
    let is_front = move || is(|stage, tile| stage.front() == Some(tile));
    // Again every second, because scrolling and other windows tell nobody.
    on_change(move || {
        desk.clock.track();
        stage.track();
        let is_seen = visible.get() && !document().hidden();
        if is_mine || is_left() {
            return;
        }
        if !is_seen {
            picture.with_value(|picture| desk.show(picture, (0, 0)));
            return;
        }
        request_animation_frame(move || {
            if let Some(Some(node)) = node.try_get_untracked() {
                picture.with_value(|picture| desk.show(picture, size(&node)));
            }
        });
    });
    let own = picture.get_value();
    on_cleanup(move || {
        if !is_mine {
            desk.hide(&own);
        }
    });
    let row = move || {
        let found = desk.read(|session| {
            let rows = &session.call()?.participants;
            let is = |row: &&Participant| tile.with_value(|tile| tile.identity == row.identity);
            rows.iter().find(is).cloned()
        });
        found.flatten()
    };
    // Whoever has left keeps their name for as long as their place.
    let name = Memo::new(move |before: Option<&String>| {
        let Some(row) = row() else {
            return before.cloned().unwrap_or_default();
        };
        let name = text::name(desk, &row.user, row.guest.as_ref());
        if is_share {
            format!("{name}'s screen")
        } else if is_mine {
            format!("{name} (you)")
        } else {
            name
        }
    });
    let words = move || {
        if is_left() {
            return if is_share {
                "Not shared any more"
            } else {
                "Left the call"
            }
            .to_owned();
        }
        let row = row().filter(|_| !is_share);
        row.map_or(String::new(), |row| text::state(desk, &row))
    };
    let speaks = move || {
        let who = tile.with_value(|tile| tile.identity.clone());
        !is_share && desk.voices.with(|all| all.contains_key(&who))
    };
    let has_picture = move || picture.with_value(|key| desk.stream(key)).is_some() && !is_left();
    let label = fresh_id("seat");
    let described = label.clone();
    view! {
        <li
            class="seat"
            node_ref=node
            class:front=is_front
            class:speaking=speaks
            class:screen=is_share
        >
            <Show
                when=has_picture
                fallback=move || {
                    let letter = move || {
                        name.with(|name| name.chars().take(1).collect::<String>())
                    };
                    view! {
                        <span class="letter" aria-hidden="true">
                            {move || letter()}
                        </span>
                    }
                }
            >
                {film(desk, picture, is_mine)}
            </Show>
            <p class="seat-name">
                <span id=label.clone()>{move || name.get()}</span>
                " "
                <span class="hint">{move || words()}</span>
            </p>
            <Show when=move || !is_left()>
                <div class="seat-buttons">
                    {(!is_share).then(|| manage.button(desk, row))}
                    <button
                        class="button"
                        type="button"
                        aria-pressed=move || is(Stage::is_pinned).to_string()
                        aria-describedby=described.clone()
                        on:click=move |_| {
                            change(stage, |stage| tile.with_value(|tile| stage.pin(tile)));
                        }
                    >
                        "Put in front"
                    </button>
                </div>
            </Show>
        </li>
    }
    .into_any()
}

fn film(desk: Desk, picture: StoredValue<Picture>, is_mine: bool) -> AnyView {
    let node = NodeRef::<html::Video>::new();
    on_change(move || {
        let stream = picture.with_value(|picture| desk.stream(picture));
        let Some(node) = node.get() else { return };
        // As an attribute it says how it begins, and a browser plays only what is
        // silent. The sound comes from the engine.
        node.set_muted(true);
        // The same one again would interrupt it.
        if node.src_object() != stream {
            node.set_src_object(stream.as_ref());
        }
    });
    let mirrored = move || is_mine && desk.has(Switch::Mirror);
    // Its owner is named beside it.
    view! {
        <video node_ref=node class:mirror=mirrored autoplay playsinline aria-hidden="true"></video>
    }
    .into_any()
}
