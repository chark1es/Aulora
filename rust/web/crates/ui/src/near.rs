//! What waits until somebody comes near it.
use js_sys::Array;
use leptos::{html, prelude::*};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit};

/// Stands at the end of a list that is drawn in steps, and says so. `then` draws the next one,
/// which has an end of its own. Its box reaches up over the last rows, so it runs a good while
/// before the end is on screen, and also when the focus is on the last row: otherwise the next
/// key would lead out of the list.
pub fn follows(words: &'static str, then: impl Fn() + 'static) -> AnyView {
    let node = NodeRef::new();
    when_near(node, then);
    view! {
        <span class="hint follows" node_ref=node>
            {words}
        </span>
    }
    .into_any()
}

/// Runs `then` once, as soon as an element is on screen or nearly.
pub fn when_near(node: NodeRef<html::Span>, then: impl Fn() + 'static) {
    type Held = (IntersectionObserver, Closure<dyn FnMut(Array)>);
    let held = StoredValue::new_local(None::<Held>);
    let then = Rc::new(then);
    Effect::new(move |_| {
        let Some(element) = node.get() else { return };
        if held.with_value(Option::is_some) {
            return;
        }
        let near = then.clone();
        let hear = Closure::<dyn FnMut(Array)>::new(move |entries: Array| {
            let on_screen = entries.iter().any(|entry| {
                let entry: IntersectionObserverEntry = entry.unchecked_into();
                entry.is_intersecting()
            });
            if on_screen {
                held.try_update_value(|held| {
                    if let Some((observer, _)) = held {
                        observer.disconnect();
                    }
                });
                near();
            }
        });
        let options = IntersectionObserverInit::new();
        options.set_root_margin("200px");
        let hears = hear.as_ref().unchecked_ref();
        match IntersectionObserver::new_with_options(hears, &options) {
            Ok(observer) => {
                observer.observe(&element);
                held.set_value(Some((observer, hear)));
            }
            Err(_) => then(),
        }
    });
    on_cleanup(move || {
        held.try_update_value(|held| {
            if let Some((observer, _)) = held.take() {
                observer.disconnect();
            }
        });
    });
}
