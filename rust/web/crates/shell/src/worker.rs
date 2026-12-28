//! The service worker's page side: offline start, updates and wakes.
use crate::Shell;
use js_sys::{Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MessageEvent, ServiceWorker, ServiceWorkerContainer, ServiceWorkerRegistration,
    ServiceWorkerState,
};

#[derive(Clone, Copy)]
pub struct Worker {
    registration: StoredValue<Option<ServiceWorkerRegistration>, LocalStorage>,
    ready: RwSignal<bool>,
}

fn container() -> Option<ServiceWorkerContainer> {
    // Missing on plain HTTP and in some private windows.
    Reflect::get(&window().navigator(), &"serviceWorker".into())
        .ok()?
        .dyn_into()
        .ok()
}

fn forever(work: impl FnMut() + 'static) -> js_sys::Function {
    Closure::<dyn FnMut()>::new(work)
        .into_js_value()
        .unchecked_into()
}

impl Worker {
    pub fn new() -> Self {
        Self {
            registration: StoredValue::new_local(None),
            ready: RwSignal::new(false),
        }
    }

    /// A newer client is downloaded and waits.
    pub fn update_ready(&self) -> Signal<bool> {
        self.ready.into()
    }

    pub fn start(&self, shell: Shell) {
        let Some(container) = container() else {
            return;
        };
        let wake = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let kind = Reflect::get(&event.data(), &"type".into()).ok();
            if kind.and_then(|k| k.as_string()).as_deref() == Some("wake") {
                shell.live().retry();
            }
        });
        let _ =
            container.add_event_listener_with_callback("message", wake.as_ref().unchecked_ref());
        wake.forget();
        let worker = *self;
        spawn_local(async move {
            // This also replaces the 1.x worker, which had the same scope.
            let Ok(registration) = JsFuture::from(container.register("/sw.js")).await else {
                return;
            };
            let registration: ServiceWorkerRegistration = registration.unchecked_into();
            worker.registration.set_value(Some(registration.clone()));
            // A first visit has no controller, and its worker isn't an update.
            if container.controller().is_some() {
                worker.ready.set(registration.waiting().is_some());
            }
            let found = registration.clone();
            registration.set_onupdatefound(Some(&forever(move || {
                if let Some(new) = found.installing() {
                    worker.follow(new);
                }
            })));
        });
    }

    fn follow(&self, new: ServiceWorker) {
        let worker = *self;
        let state = new.clone();
        new.set_onstatechange(Some(&forever(move || {
            let waits = state.state() == ServiceWorkerState::Installed;
            if waits && container().is_some_and(|c| c.controller().is_some()) {
                worker.ready.set(true);
            }
        })));
    }

    /// Switches to the newer client. Without one, asks the server again.
    pub fn update(&self) {
        let registration = self.registration.with_value(Clone::clone);
        spawn_local(async move {
            let Some(registration) = registration else {
                let _ = window().location().reload();
                return;
            };
            if let Ok(asked) = registration.update() {
                let _ = JsFuture::from(asked).await;
            }
            match (container(), registration.waiting()) {
                (Some(container), Some(waiting)) => {
                    container.set_oncontrollerchange(Some(&forever(|| {
                        let _ = window().location().reload();
                    })));
                    let message = Object::new();
                    let _ = Reflect::set(&message, &"type".into(), &"take-over".into());
                    let _ = waiting.post_message(&JsValue::from(message));
                }
                _ => {
                    let _ = window().location().reload();
                }
            }
        });
    }
}
