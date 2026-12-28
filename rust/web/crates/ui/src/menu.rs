//! The menu of a right click, of the context-menu key and of a long press.
//!
//! It offers what a dialog or a button offers too, so nobody depends on
//! finding it. A view has one [`Menu`], draws it once, and opens it from the
//! `contextmenu` event of whatever holds the things that it is about:
//!
//! ```ignore
//! on:contextmenu=move |event| {
//!     if let Some(card) = Menu::asked(&event, "[data-card]") {
//!         menu.open(&event, &card, "Card", vec![MenuItem::new("Open", move || …)]);
//!     }
//! }
//! ```
use crate::{Icon, icon, once_drawn};
use leptos::{
    ev::{FocusEvent, KeyboardEvent, MouseEvent},
    html,
    prelude::*,
};
use std::{cell::Cell, sync::Arc};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, MouseEventInit, Node};

/// This much stays free between the menu and the edge of the page.
const MARGIN: f64 = 8.;
/// So far below its upper edge a tall thing has its menu, if a key asked for it.
const BELOW: f64 = 32.;
/// These have a menu of the browser's own, which can do more with them.
const TAKEN: &str = "a[href], input, textarea, select, img, video, audio";
const ITEM: &str = "[role=menuitem]";

thread_local! {
    /// Whether text was selected when the last press began. `None` after a key.
    static PRESSED: Cell<Option<bool>> = const { Cell::new(None) };
    static LISTENS: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone)]
pub struct MenuItem {
    icon: Option<Icon>,
    name: String,
    danger: bool,
    run: Arc<dyn Fn() + Send + Sync>,
}

impl MenuItem {
    pub fn new(name: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            icon: None,
            name: name.into(),
            danger: false,
            run: Arc::new(run),
        }
    }

    pub fn icon(mut self, icon: impl Into<Option<Icon>>) -> Self {
        self.icon = icon.into();
        self
    }

    /// For what can't be undone.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

#[derive(Clone)]
struct Shown {
    label: String,
    items: Vec<MenuItem>,
    at: (f64, f64),
}

#[derive(Clone, Copy)]
pub struct Menu {
    shown: RwSignal<Option<Shown>>,
    node: NodeRef<html::Div>,
    /// What gets the focus back.
    back: StoredValue<Option<HtmlElement>, LocalStorage>,
}

impl Default for Menu {
    fn default() -> Self {
        listen();
        Self {
            shown: RwSignal::new(None),
            node: NodeRef::new(),
            back: StoredValue::new_local(None),
        }
    }
}

impl Menu {
    /// The thing that a menu was asked for, by a selector for it. `None` if the
    /// browser's own menu serves better: with Shift, on selected text, and on a
    /// field, a picture or a link inside of the thing. A link right below the
    /// thing is its name, and belongs to it.
    pub fn asked(event: &MouseEvent, selector: &str) -> Option<HtmlElement> {
        let target: Element = event.target()?.dyn_into().ok()?;
        let thing: HtmlElement = target.closest(selector).ok()??.dyn_into().ok()?;
        let taken = target.closest(TAKEN).ok().flatten().is_some_and(|own| {
            thing.contains(Some(&own)) && !thing.is_same_node(own.parent_node().as_ref())
        });
        // On a Mac, a right click on a word selects it. That isn't a selection
        // that someone made.
        let by_hand = PRESSED
            .get()
            .is_some_and(|selected| event.shift_key() || (selected && holds_selection(&thing)));
        (!taken && !by_hand).then_some(thing)
    }

    /// Opens it where the pointer is, or at the thing for a key. The browser's
    /// own menu stays away, unless there is nothing to offer.
    pub fn open(
        &self,
        event: &MouseEvent,
        thing: &HtmlElement,
        label: impl Into<String>,
        items: Vec<MenuItem>,
    ) {
        if items.is_empty() {
            return;
        }
        event.prevent_default();
        let place = thing.get_bounding_client_rect();
        let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
        let inside = (place.left()..=place.right()).contains(&x)
            && (place.top()..=place.bottom()).contains(&y);
        let at = if inside {
            (x, y)
        } else {
            let below = place.height().min(BELOW);
            (place.left() + MARGIN, place.top() + below)
        };
        let focused = document().active_element();
        // Not every browser gives something the focus for a right click.
        let can_have_it = || {
            if thing.has_attribute("tabindex") {
                return Some(thing.clone().into());
            }
            thing.query_selector("a[href], button").ok().flatten()
        };
        let back = focused
            .filter(|focused| thing.contains(Some(focused)))
            .or_else(can_have_it)
            .and_then(|back: Element| back.dyn_into().ok());
        self.back.set_value(back);
        self.shown.set(Some(Shown {
            label: label.into(),
            items,
            at,
        }));
        let menu = *self;
        once_drawn(move || menu.place());
    }

    /// Puts it where all of it is on the page, and the focus on its first item.
    fn place(&self) {
        let at = self
            .shown
            .try_with_untracked(|shown| Some(shown.as_ref()?.at));
        let node = self.node.try_get_untracked().flatten();
        let (Some(at), Some(node)) = (at.flatten(), node) else {
            return;
        };
        // Above everything else, and never cut off by what it stands in.
        let _ = node.show_popover();
        let Some(page) = document().document_element() else {
            return;
        };
        let size = node.get_bounding_client_rect();
        let fit = |at: f64, size: f64, page: i32, other_side: f64| {
            let page = f64::from(page) - MARGIN;
            let at = if at + size <= page { at } else { other_side };
            at.min(page - size).max(MARGIN)
        };
        let left = fit(at.0, size.width(), page.client_width(), f64::MAX);
        let above = at.1 - size.height();
        let above = if above < MARGIN { f64::MAX } else { above };
        let top = fit(at.1, size.height(), page.client_height(), above);
        let style = HtmlElement::style(&node);
        let _ = style.set_property("left", &format!("{left}px"));
        let _ = style.set_property("top", &format!("{top}px"));
        if let Some(first) = self.items().first() {
            let _ = first.focus();
        }
    }

    fn items(&self) -> Vec<HtmlElement> {
        let found = self.node.try_get_untracked().flatten();
        let Some(found) = found.and_then(|node| node.query_selector_all(ITEM).ok()) else {
            return vec![];
        };
        (0..found.length())
            .filter_map(|at| found.get(at)?.dyn_into().ok())
            .collect()
    }

    /// The focus goes back first, so that a dialog that opens next returns it
    /// to the same place.
    fn close(&self) {
        let back = self.back.try_update_value(Option::take).flatten();
        if let Some(back) = back {
            let _ = back.focus();
        }
        self.shown.try_set(None);
    }

    fn key(&self, event: &KeyboardEvent) {
        let items = self.items();
        let Some(last) = items.len().checked_sub(1) else {
            return;
        };
        let focused = document().active_element();
        let at = items.iter().position(|item| {
            let item: &Element = item;
            focused.as_ref() == Some(item)
        });
        let key = event.key();
        let to = match key.as_str() {
            "ArrowDown" => at.filter(|at| *at < last).map_or(0, |at| at + 1),
            "ArrowUp" => at.filter(|at| *at > 0).map_or(last, |at| at - 1),
            "Home" => 0,
            "End" => last,
            "Escape" | "Tab" => {
                event.prevent_default();
                self.close();
                return;
            }
            // The next one that begins with this letter.
            letter if letter.chars().count() == 1 && letter != " " => {
                let letter = letter.to_lowercase();
                let from = at.map_or(0, |at| at + 1);
                let count = items.len();
                let found = (from..from + count).map(|at| at % count).find(|at| {
                    let name = items[*at].text_content().unwrap_or_default();
                    name.trim().to_lowercase().starts_with(&letter)
                });
                let Some(found) = found else { return };
                found
            }
            _ => return,
        };
        if event.ctrl_key() || event.alt_key() || event.meta_key() {
            return;
        }
        event.prevent_default();
        let _ = items[to].focus();
    }

    /// Goes away with the focus: after a click elsewhere, or in another window.
    fn left(&self, event: &FocusEvent) {
        let to = event
            .related_target()
            .and_then(|to| to.dyn_into::<Node>().ok());
        let node = self.node.try_get_untracked().flatten();
        if !node.is_some_and(|node| node.contains(to.as_ref())) {
            self.shown.try_set(None);
        }
    }

    pub fn draw(self) -> AnyView {
        let menu = self;
        let draw = move |item: MenuItem| {
            let run = item.run;
            view! {
                <button
                    class="menu-item"
                    class:danger=item.danger
                    type="button"
                    role="menuitem"
                    tabindex="-1"
                    on:click=move |_| {
                        menu.close();
                        run();
                    }
                >
                    {item.icon.map(icon)}
                    <span>{item.name}</span>
                </button>
            }
        };
        (move || {
            menu.shown.get().map(|shown| {
                view! {
                    <div
                        class="menu"
                        role="menu"
                        popover="manual"
                        tabindex="-1"
                        aria-label=shown.label
                        node_ref=menu.node
                        on:keydown=move |event| menu.key(&event)
                        on:focusout=move |event| menu.left(&event)
                        // Safari takes the focus away from a button that is clicked.
                        on:mousedown=|event| event.prevent_default()
                        on:contextmenu=|event| event.prevent_default()
                    >
                        {shown.items.into_iter().map(draw).collect_view()}
                    </div>
                }
            })
        })
        .into_any()
    }
}

fn holds_selection(thing: &Node) -> bool {
    let selection = window().get_selection().ok().flatten();
    selection.is_some_and(|selection| {
        !selection.is_collapsed()
            && selection.contains_node_with_allow_partial_containment(thing, true) == Ok(true)
    })
}

/// Once for the page.
fn listen() {
    if LISTENS.replace(true) {
        return;
    }
    let _ = window_event_listener(leptos::ev::pointerdown, |_| {
        let selection = window().get_selection().ok().flatten();
        PRESSED.set(Some(selection.is_some_and(|own| !own.is_collapsed())));
    });
    let mac = window()
        .navigator()
        .platform()
        .is_ok_and(|name| name.starts_with("Mac"));
    let _ = window_event_listener(leptos::ev::keydown, move |event| {
        PRESSED.set(None);
        // A Mac has no key for menus, and does nothing by itself with this one.
        if mac && event.shift_key() && event.key() == "F10" && ask_focused() {
            event.prevent_default();
        }
    });
}

/// Whether a menu opened.
fn ask_focused() -> bool {
    let event = MouseEventInit::new();
    event.set_bubbles(true);
    event.set_cancelable(true);
    let event = MouseEvent::new_with_mouse_event_init_dict("contextmenu", &event);
    let (Ok(event), Some(focused)) = (event, document().active_element()) else {
        return false;
    };
    focused.dispatch_event(&event) == Ok(false)
}
