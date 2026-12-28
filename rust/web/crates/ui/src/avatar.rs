use js_sys::{Array, JsString};
use leptos::{html, prelude::*};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit};

/// What stands in the place of somebody's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// They have uploaded none, or it can't be loaded.
    Drawn,
    /// Nobody knows yet, or it is on its way.
    Coming,
    At(String),
}

/// The picture of a person, or of a workspace with `square`. It has its size
/// from the first moment, so nothing moves when an uploaded one arrives. Its
/// name stands beside it, so a screen reader hears nothing of it.
#[component]
pub fn Avatar(
    /// What the generated one is drawn from: `aulora_client_avatars::person`
    /// of an account, or the seed of a workspace's icon.
    #[prop(into)]
    seed: Signal<String>,
    #[prop(into)] picture: Signal<Picture>,
    /// In pixels.
    #[prop(default = 32)]
    size: u32,
    #[prop(default = false)] square: bool,
    #[prop(optional)] node: NodeRef<html::Span>,
) -> impl IntoView {
    // The address that couldn't be shown. Another one gets its own chance.
    let broken = RwSignal::new(None::<String>);
    let shown = Memo::new(move |_| match picture.get() {
        Picture::At(at) if broken.with(|broken| broken.as_ref() == Some(&at)) => Picture::Drawn,
        picture => picture,
    });
    let inside = move || match shown.get() {
        Picture::Drawn => {
            let svg = Memo::new(move |_| seed.with(|seed| drawn(seed)));
            view! { <span inner_html=move || svg.get()></span> }.into_any()
        }
        Picture::Coming => ().into_any(),
        Picture::At(at) => {
            let own = at.clone();
            view! {
                <img
                    src=at
                    alt=""
                    draggable="false"
                    on:error=move |_| broken.set(Some(own.clone()))
                />
            }
            .into_any()
        }
    };
    let side = format!("{size}px");
    view! {
        <span
            class="avatar"
            class:square=square
            style:width=side.clone()
            style:height=side
            aria-hidden="true"
            node_ref=node
        >
            {inside}
        </span>
    }
}

/// The crate has no tables of letters here, because the browser has them.
fn drawn(seed: &str) -> String {
    if seed.is_ascii() {
        return aulora_client_avatars::svg(seed);
    }
    let seed = JsString::from(seed).normalize("NFC").to_lower_case();
    aulora_client_avatars::svg(&String::from(seed))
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
