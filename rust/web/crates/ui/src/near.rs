//! What waits until somebody comes near it.
use crate::once_drawn;
use js_sys::Array;
use leptos::{html, prelude::*};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{
    Element, IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, Node,
};

/// Stands at the end of a list that is drawn in steps, and says so. `then` draws the next one,
/// which has an end of its own. Its box reaches up over the last rows, so it runs a good while
/// before the end is on screen. It also runs when the focus comes to one of those rows, whatever
/// is on screen: otherwise the next key would lead out of the list.
///
/// The list is all that stands before it in the same `<section>`.
pub fn follows(words: &'static str, then: impl Fn() + 'static) -> AnyView {
    let node = NodeRef::new();
    let then = Rc::new(then);
    let near = then.clone();
    when_near(node, move || near());
    let look = Rc::new(move |at: Option<Element>| {
        let end = node.try_get_untracked().flatten();
        if let (Some(end), Some(at)) = (end, at)
            && is_near(&end, &at)
        {
            then();
        }
    });
    // The focus can be there already, on a card that has just been moved.
    let now = look.clone();
    once_drawn(move || now(document().active_element()));
    let comes = window_event_listener_untyped("focusin", move |event| {
        look(event.target().and_then(|target| target.dyn_into().ok()));
    });
    on_cleanup(move || comes.remove());
    view! {
        <span class="hint follows" node_ref=node>
            {words}
        </span>
    }
    .into_any()
}

/// Whether something in the list is one of the rows that the end's box reaches up to.
fn is_near(end: &Element, at: &Element) -> bool {
    let list = end.closest("section").ok().flatten();
    list.is_some_and(|list| list.contains(Some(at)))
        && at.compare_document_position(end) & Node::DOCUMENT_POSITION_FOLLOWING != 0
        && end.get_bounding_client_rect().top() < at.get_bounding_client_rect().bottom()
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
