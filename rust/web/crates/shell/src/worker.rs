//! The service worker's page side: offline start, updates and wakes.
use crate::{Shell, session::pause};
use js_sys::{Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use std::{rc::Rc, time::Duration};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MessageEvent, ServiceWorker, ServiceWorkerContainer, ServiceWorkerRegistration,
    ServiceWorkerState,
};

const FIRST_SCREEN: Duration = Duration::from_secs(3);
/// How long the first installation may take before nobody waits for it any more. It brings
/// everything that the client has.
const LONGEST: f64 = 60_000.;
const LOOK: Duration = Duration::from_millis(200);
/// Until it is tried again after it failed.
const ANOTHER_TRY: Duration = Duration::from_secs(600);

/// Hears what the worker says: its kind, and the message with everything in it.
type Listener = Rc<dyn Fn(&str, &MessageEvent)>;

#[derive(Clone, Copy)]
pub struct Worker {
    listeners: StoredValue<Vec<Listener>, LocalStorage>,
    registration: StoredValue<Option<ServiceWorkerRegistration>, LocalStorage>,
    ready: RwSignal<bool>,
    unshown: RwSignal<bool>,
    /// Something goes on that a reload would end.
    held: RwSignal<bool>,
    /// Somebody asked for the newer client meanwhile.
    wanted: RwSignal<bool>,
}

fn container() -> Option<ServiceWorkerContainer> {
    // Missing on plain HTTP and in some private windows.
    Reflect::get(&window().navigator(), &"serviceWorker".into())
        .ok()?
        .dyn_into()
        .ok()
}

/// This also replaces the 1.x worker, which had the same scope. For a worker that is there
/// already, it only brings its registration.
async fn register(container: &ServiceWorkerContainer) -> Option<ServiceWorkerRegistration> {
    let found = JsFuture::from(container.register("/sw.js")).await.ok()?;
    // A browser that is told to have no workers can answer with nothing.
    found.dyn_into().ok()
}

/// Waits until this worker runs. False if its first installation failed, such as because one
/// file didn't come. The browser says that nowhere else: its own `ready` waits for ever.
async fn runs(registration: &ServiceWorkerRegistration) -> bool {
    let began = js_sys::Date::now();
    let mut missing = 0;
    while registration.active().is_none() {
        let comes = registration.installing().is_some() || registration.waiting().is_some();
        // Between two steps it can be in none of them for a moment.
        missing = if comes { 0 } else { missing + 1 };
        if missing > 2 || js_sys::Date::now() - began > LONGEST {
            return false;
        }
        pause(LOOK).await;
    }
    true
}

/// A worker that runs, for whoever can't do without one now. After a failure this is another
/// try.
pub(crate) async fn running() -> Option<ServiceWorkerRegistration> {
    let registration = register(&container()?).await?;
    runs(&registration).await.then_some(registration)
}

fn tell(worker: &ServiceWorker, kind: &str) {
    let message = Object::new();
    let _ = Reflect::set(&message, &"type".into(), &kind.into());
    let _ = worker.post_message(&JsValue::from(message));
}

fn forever(work: impl FnMut() + 'static) -> js_sys::Function {
    Closure::<dyn FnMut()>::new(work)
        .into_js_value()
        .unchecked_into()
}

impl Worker {
    pub fn new() -> Self {
        Self {
            listeners: StoredValue::new_local(vec![]),
            registration: StoredValue::new_local(None),
            ready: RwSignal::new(false),
            unshown: RwSignal::new(false),
            held: RwSignal::new(false),
            wanted: RwSignal::new(false),
        }
    }

    pub fn hear(&self, listener: impl Fn(&str, &MessageEvent) + 'static) {
        self.listeners.update_value(|l| l.push(Rc::new(listener)));
    }

    /// Nothing before the browser has it, such as in the first seconds of a first visit.
    pub fn registration(&self) -> Option<ServiceWorkerRegistration> {
        self.registration.with_value(Clone::clone)
    }

    /// The browser refused a notification while the client wasn't in view.
    pub fn unshown(&self) -> Signal<bool> {
        self.unshown.into()
    }

    pub fn unshown_seen(&self) {
        self.unshown.set(false);
        self.registration.with_value(|r| {
            if let Some(active) = r.as_ref().and_then(ServiceWorkerRegistration::active) {
                tell(&active, "unshown-seen");
            }
        });
    }

    /// A newer client is downloaded and waits.
    pub fn update_ready(&self) -> Signal<bool> {
        self.ready.into()
    }

    pub fn start(&self, shell: Shell) {
        let Some(container) = container() else {
            return;
        };
        let worker = *self;
        let heard = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let kind = Reflect::get(&event.data(), &"type".into()).ok();
            let Some(kind) = kind.and_then(|k| k.as_string()) else {
                return;
            };
            match kind.as_str() {
                "wake" => shell.live().retry(),
                "unshown" => worker.unshown.set(true),
                _ => {}
            }
            for listener in worker.listeners.with_value(Clone::clone) {
                listener(&kind, &event);
            }
        });
        let _ =
            container.add_event_listener_with_callback("message", heard.as_ref().unchecked_ref());
        heard.forget();
        spawn_local(async move {
            if container.controller().is_none() {
                // On a first visit, the worker downloads everything that comes
                // later. The first screen has the network before that.
                pause(FIRST_SCREEN).await;
            }
            let registration = loop {
                let Some(registration) = register(&container).await else {
                    return;
                };
                worker.registration.set_value(Some(registration.clone()));
                if runs(&registration).await {
                    break registration;
                }
                pause(ANOTHER_TRY).await;
            };
            // A first visit has no controller, and its worker isn't an update.
            if container.controller().is_some() {
                worker.ready.set(registration.waiting().is_some());
            }
            if let Some(active) = registration.active() {
                tell(&active, "any-unshown");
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

    pub fn is_held(&self) -> bool {
        self.held.get()
    }

    /// Whether the page reloads by itself once nothing holds it any more.
    pub fn is_wanted(&self) -> bool {
        self.wanted.get()
    }

    /// Nothing reloads the page from now on, or it may again. Whoever asked meanwhile gets
    /// it then.
    pub fn hold(&self, on: bool) {
        if self.held.get_untracked() == on {
            return;
        }
        self.held.set(on);
        if !on && self.wanted.get_untracked() {
            self.wanted.set(false);
            self.switch();
        }
    }

    /// Switches to the newer client, at once or when nothing holds it any more. Without
    /// one, asks the server again.
    pub fn update(&self) {
        if self.held.get_untracked() {
            self.wanted.set(true);
        } else {
            self.switch();
        }
    }

    fn switch(&self) {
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
                    tell(&waiting, "take-over");
                }
                _ => {
                    let _ = window().location().reload();
                }
            }
        });
    }
}
