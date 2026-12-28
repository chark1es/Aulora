//! What waits until somebody comes near it.
use js_sys::Array;
use leptos::{html, prelude::*};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit};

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
