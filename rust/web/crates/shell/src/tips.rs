//! Short names beside controls that show only an icon. A control asks for one with
//! `data-tip`, and one layer over the page draws them all.
//!
//! They come with a mouse that rests and with the keyboard's focus, stay while the
//! mouse or the focus is there, and Escape takes them away. A finger brings none. Screen
//! readers have the control's own label, so they don't hear these.
use aulora_api::Id;
use aulora_web_ui::follow;
use leptos::{html, prelude::*};
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, KeyboardEvent, PointerEvent};

const REST: Duration = Duration::from_millis(400);
/// Enough to move the mouse from the control onto its tip.
const LINGER: Duration = Duration::from_millis(150);
const GAP: f64 = 8.;
/// Below a control, if there is so much room.
const ROOM: f64 = 48.;

#[derive(Clone, PartialEq)]
struct Tip {
    text: String,
    beside: bool,
    /// Left, right, top and bottom.
    place: [String; 4],
}

fn measure(anchor: &Element) -> Option<Tip> {
    let text = anchor.get_attribute("data-tip")?;
    let size = |value: Result<JsValue, JsValue>| value.ok()?.as_f64();
    let (width, height) = (
        size(window().inner_width())?,
        size(window().inner_height())?,
    );
    let own = anchor.get_bounding_client_rect();
    let px = |value: f64| format!("{value:.0}px");
    let auto = String::from("auto");
    // Beside a rail that stands, and below everything else.
    let rail = anchor.closest(".rail").ok().flatten();
    let beside = rail.is_some_and(|rail| {
        let rail = rail.get_bounding_client_rect();
        rail.height() > rail.width()
    });
    let place = if beside {
        let middle = own.top() + own.height() / 2.;
        [px(own.right() + GAP), auto.clone(), px(middle), auto]
    } else {
        // Along the edge that is nearer to the middle, so that it stays in the page.
        let (left, right) = if own.left() + own.width() / 2. < width / 2. {
            (px(own.left().max(GAP)), auto.clone())
        } else {
            (auto.clone(), px((width - own.right()).max(GAP)))
        };
        if own.bottom() + ROOM < height {
            [left, right, px(own.bottom() + GAP), auto]
        } else {
            [left, right, auto, px(height - own.top() + GAP)]
        }
    };
    Some(Tip {
        text,
        beside,
        place,
    })
}

/// `account` is whoever is signed in.
pub fn tips(account: Signal<Option<Id>>) -> impl IntoView {
    let tip = RwSignal::new(None::<Tip>);
    let anchor = StoredValue::new_local(None::<Element>);
    // The focus brought it, so only the keyboard or a click takes it away. A mouse that
    // rests doesn't: browsers say that it is over something new when the page changes
    // below it, and a tip that comes or goes is such a change.
    let held = StoredValue::new(false);
    // Only the last wish counts.
    let round = StoredValue::new(0_u32);
    let next = move || {
        round.update_value(|round| *round = round.wrapping_add(1));
        round.get_value()
    };
    let show = move |on: Element, wait: Duration, focused: bool| {
        if anchor.with_value(|now| now.as_ref() == Some(&on)) {
            held.update_value(|held| *held |= focused);
            return;
        }
        anchor.set_value(Some(on.clone()));
        held.set_value(focused);
        let own = next();
        set_timeout(
            move || {
                if round.get_value() == own && on.is_connected() {
                    tip.set(measure(&on));
                }
            },
            wait,
        );
    };
    let hide = move |wait: Duration| {
        anchor.set_value(None);
        held.set_value(false);
        let own = next();
        if wait.is_zero() {
            tip.set(None);
            return;
        }
        set_timeout(
            move || {
                if round.get_value() == own {
                    tip.set(None);
                }
            },
            wait,
        );
    };
    let at = |event: &web_sys::Event, place: &str| {
        let target = event.target()?.dyn_into::<Element>().ok()?;
        target.closest(place).ok()?
    };
    let _ = window_event_listener_untyped("pointerover", move |event| {
        if event.unchecked_ref::<PointerEvent>().pointer_type() == "touch" {
            return;
        }
        if let Some(on) = at(&event, "[data-tip]") {
            // The next one comes at once while one is there.
            let wait = if tip.with_untracked(Option::is_some) {
                Duration::ZERO
            } else {
                REST
            };
            show(on, wait, false);
        } else if held.get_value() {
            // It stays.
        } else if at(&event, ".tip").is_some() {
            next();
        } else if anchor.with_value(Option::is_some) || tip.with_untracked(Option::is_some) {
            hide(LINGER);
        }
    });
    let _ = window_event_listener_untyped("focusin", move |event| {
        let on = at(&event, "[data-tip]");
        if let Some(on) = on.filter(|on| on.matches(":focus-visible") == Ok(true)) {
            show(on, Duration::ZERO, true);
        }
    });
    for name in ["focusout", "pointerdown"] {
        let _ = window_event_listener_untyped(name, move |_| hide(Duration::ZERO));
    }
    let _ = window_event_listener_untyped("keydown", move |event| {
        if event.unchecked_ref::<KeyboardEvent>().key() == "Escape" {
            hide(Duration::ZERO);
        }
    });
    // What it stood beside goes with the account, and the browser says nothing of that.
    follow(move || account.get(), move || hide(Duration::ZERO));
    let node = NodeRef::<html::Div>::new();
    Effect::new(move |_| {
        let there = tip.with(Option::is_some);
        let Some(node) = node.get() else { return };
        // Over dialogs too. A browser without this shows it below them.
        let _ = if there {
            node.show_popover()
        } else {
            node.hide_popover()
        };
    });
    let place = move |edge: usize| {
        tip.with(|tip| {
            let tip = tip.as_ref();
            tip.map_or_else(|| "auto".to_owned(), |tip| tip.place[edge].clone())
        })
    };
    view! {
        <div
            node_ref=node
            class="tip"
            class:beside=move || tip.with(|tip| tip.as_ref().is_some_and(|tip| tip.beside))
            popover="manual"
            aria-hidden="true"
            style:left=move || place(0)
            style:right=move || place(1)
            style:top=move || place(2)
            style:bottom=move || place(3)
        >
            {move || tip.with(|tip| tip.as_ref().map(|tip| tip.text.clone()))}
        </div>
    }
}
