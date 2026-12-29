//! Parts of the client that come after the first screen. Each is loaded when
//! someone opens it, or a little later in the background, so that it also
//! opens without a connection.
use crate::{Badge, Feature, Place, Route, Shell, View, session::pause, shell::heading_focused};
use aulora_api::Config;
use aulora_web_client::{
    Link,
    log::{self, Level},
};
use leptos::{prelude::*, task::spawn_local};
use std::{pin::Pin, time::Duration};

/// Leaves the network to the first screen.
const BACKGROUND: Duration = Duration::from_secs(3);

const FAILED: &str = "This part of Aulora couldn't be loaded. Check your connection and try again. \
                      If the server has just been updated, reload the page.";

/// Draws something of a part. Only a feature's view has a place.
pub type Draw = fn(Shell, Option<Place>) -> AnyView;
/// `None` if the part couldn't be loaded. Asking again tries again.
pub type Loading = Pin<Box<dyn Future<Output = Option<Draw>>>>;
pub type Part = fn() -> Loading;

async fn get(part: Part) -> Option<Draw> {
    let found = part().await;
    if found.is_none() {
        log::record(
            Level::Error,
            "parts",
            "a part of the client couldn't be loaded",
        );
    }
    found
}

#[derive(Clone, Copy)]
enum State {
    Loading,
    Here(Draw),
    Failed,
}

/// A feature whose views are in a part. What the rail needs is not.
pub struct Later<F>(pub F, pub Part);

impl<F: Feature> Feature for Later<F> {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn label(&self) -> Option<&'static str> {
        self.0.label()
    }
    fn home(&self) -> Route {
        self.0.home()
    }
    fn available(&self, config: &Config) -> bool {
        self.0.available(config)
    }
}

impl<F: View> View for Later<F> {
    fn badge(&self, shell: Shell) -> Signal<Badge> {
        self.0.badge(shell)
    }
    fn shown(&self, shell: Shell) -> Signal<bool> {
        self.0.shown(shell)
    }
    fn pane(&self, shell: Shell) -> Option<AnyView> {
        self.0.pane(shell)
    }
    fn title(&self, route: &Route) -> &'static str {
        self.0.title(route)
    }
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let title = place.route.with_untracked(|route| self.0.title(route));
        later(shell, title, self.1, Some(place))
    }
}

/// Draws a part once it is here. Until then, and if it can't be loaded, it says
/// so under `title`.
pub fn later(shell: Shell, title: &'static str, part: Part, place: Option<Place>) -> AnyView {
    later_in(shell, part, place, move |inside| {
        if place.is_some() {
            view! {
                <div class="page">
                    <h1>{title}</h1>
                    {inside}
                </div>
            }
            .into_any()
        } else {
            view! {
                <main class="starting">
                    <h1>{title}</h1>
                    {inside}
                </main>
            }
            .into_any()
        }
    })
}

/// As [`later`], in the frame that `around` draws, with exactly one `<h1>`.
pub fn later_in(
    shell: Shell,
    part: Part,
    place: Option<Place>,
    around: impl Fn(AnyView) -> AnyView + Send + Sync + 'static,
) -> AnyView {
    let state = RwSignal::new(State::Loading);
    let load = move |again: bool| {
        state.set(State::Loading);
        spawn_local(async move {
            let found = get(part).await;
            // The heading or the button goes away, and the focus with it.
            let focused = again || heading_focused();
            // Its view can be gone by now.
            let gone = state
                .try_set(found.map_or(State::Failed, State::Here))
                .is_some();
            if gone || place.is_some_and(|place| !place.visible.get_untracked()) {
                return;
            }
            if focused {
                shell.arrive();
            } else {
                shell.retitle();
            }
        });
    };
    load(false);
    (move || match state.get() {
        // It isn't drawn again for what it reads on its way.
        State::Here(draw) => untrack(|| draw(shell, place)),
        State::Loading => around(view! { <p role="status">"Loading…"</p> }.into_any()),
        State::Failed => around(
            view! {
                <p role="alert">{FAILED}</p>
                <p>
                    <button class="button primary" type="button" on:click=move |_| load(true)>
                        "Try again"
                    </button>
                    " "
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| shell.worker().update()
                    >
                        "Reload"
                    </button>
                </p>
            }
            .into_any(),
        ),
    })
    .into_any()
}

/// Draws a part inside a view that is there already, such as a card beside its
/// board. What it needs is in the context. Until it is here, `class` holds its
/// place.
pub fn piece(shell: Shell, part: Part, class: &'static str) -> AnyView {
    let state = RwSignal::new(State::Loading);
    let load = move || {
        state.set(State::Loading);
        spawn_local(async move {
            let found = get(part).await;
            // Its view can be gone by now.
            state.try_set(found.map_or(State::Failed, State::Here));
        });
    };
    load();
    (move || match state.get() {
        State::Here(draw) => untrack(|| draw(shell, None)),
        State::Loading => view! {
            <div class=class>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </div>
        }
        .into_any(),
        State::Failed => view! {
            <div class=class>
                <p role="alert">{FAILED}</p>
                <button class="button" type="button" on:click=move |_| load()>
                    "Try again"
                </button>
            </div>
        }
        .into_any(),
    })
    .into_any()
}

/// Draws a part above every view. It has nothing to say while it is on its way, and
/// asks again with the next connection if that fails. It leaves the network to the
/// first screen, unless `soon` says that the place needs it at once.
pub fn overhead(shell: Shell, part: Part, soon: fn(&Route) -> bool) -> AnyView {
    overhead_when(shell, part, Signal::stored(false), soon)
}

/// The same for a part that somebody can want before it comes by itself.
pub fn overhead_when(
    shell: Shell,
    part: Part,
    wanted: Signal<bool>,
    soon: fn(&Route) -> bool,
) -> AnyView {
    let draw = RwSignal::new(None::<Draw>);
    let link = shell.link();
    Effect::new(move |_| {
        let wanted = wanted.get();
        if link.get() == Link::Online && draw.with_untracked(Option::is_none) {
            let place = shell.route().get_untracked();
            let soon = wanted || place.is_some_and(|route| soon(&route.view()));
            spawn_local(async move {
                if !soon {
                    pause(BACKGROUND).await;
                }
                let found = part().await;
                // It can have been here before, because somebody wanted it.
                if found.is_some() && draw.try_with_untracked(Option::is_none) == Some(true) {
                    draw.set(found);
                }
            });
        }
    });
    (move || draw.get().map(|draw| untrack(|| draw(shell, None)))).into_any()
}

/// Draws a part once one of `opens` is true, such as a dialog that few people
/// open. From then on it stays. `needs` puts into the context what it needs. If it
/// can't be loaded, the page says so, and the next click tries again.
pub fn on_first_use(
    shell: Shell,
    part: Part,
    opens: Vec<RwSignal<bool>>,
    needs: Box<dyn Fn() + Send + Sync>,
) -> AnyView {
    let found = RwSignal::new(None::<Draw>);
    let loading = RwSignal::new(false);
    Effect::new(move |_| {
        let open = opens.iter().any(|open| open.get());
        if !open || loading.get_untracked() || found.with_untracked(Option::is_some) {
            return;
        }
        loading.set(true);
        let opens = opens.clone();
        spawn_local(async move {
            let part = get(part).await;
            // Its view can be gone by now.
            if loading.try_set(false).is_some() {
                return;
            }
            if part.is_none() {
                for open in opens {
                    open.try_set(false);
                }
                shell.tell(FAILED);
            }
            found.set(part);
        });
    });
    (move || match found.get() {
        Some(draw) => {
            needs();
            untrack(|| draw(shell, None))
        }
        None => (move || {
            let waits = loading.get();
            waits.then(|| view! { <p class="hint" role="status">"Loading…"</p> })
        })
        .into_any(),
    })
    .into_any()
}

/// Loads every part once someone is connected, one after the other. After a
/// failure, the next connection goes on.
pub(crate) fn load_all(shell: Shell, parts: Vec<Part>) {
    let left = StoredValue::new(parts);
    let running = StoredValue::new(false);
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() != Link::Online || running.get_value() || left.with_value(Vec::is_empty) {
            return;
        }
        running.set_value(true);
        set_timeout(
            move || {
                spawn_local(async move {
                    while let Some(part) = left.with_value(|left| left.last().copied()) {
                        if get(part).await.is_none() {
                            break;
                        }
                        left.update_value(|left| {
                            left.pop();
                        });
                    }
                    running.set_value(false);
                });
            },
            BACKGROUND,
        );
    });
}
