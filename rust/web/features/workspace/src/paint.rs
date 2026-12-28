//! What stands in the place of a picture: the uploaded one, or else the one that is drawn from
//! an ID or a seed. Only a part of the client reaches this file, so that the first screen
//! doesn't wait for it.
use crate::workspace;
use aulora_api::{
    Id,
    // Its own name would hide the `Get` of Leptos.
    attachments::{Get as Files, MAX_IDS},
};
use aulora_client_avatars::{person, svg};
use aulora_web_client::Link;
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{Face, for_good};
use js_sys::{Array, JsString};
use leptos::{html, prelude::*, task::spawn_local};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, Response, Url,
};

/// What is known of somebody's picture.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Picture {
    /// They have uploaded none, or it can't be loaded.
    Drawn,
    /// Nobody knows yet, or it is on its way.
    Coming,
    At(String),
}

/// Those of a whole screen are asked for together.
const GATHER: Duration = Duration::from_millis(30);
const AGAIN: Duration = Duration::from_secs(5);

/// The page has one. An address of the server ends after five minutes, and it
/// lets nobody keep what is there. So each picture is loaded once and stays with
/// the page. Another picture of somebody has another ID.
#[derive(Clone, Copy)]
struct Faces {
    shell: Shell,
    loaded: RwSignal<BTreeMap<Id, Picture>>,
    wanted: StoredValue<BTreeSet<Id>>,
    asking: StoredValue<bool>,
}

thread_local! {
    static FACES: Cell<Option<Faces>> = const { Cell::new(None) };
}

/// The first picture makes it, and all others share it.
fn faces() -> Faces {
    FACES.get().unwrap_or_else(|| {
        let faces = for_good(|| begin(workspace().shell()));
        FACES.set(Some(faces));
        faces
    })
}

fn begin(shell: Shell) -> Faces {
    let faces = Faces {
        shell,
        loaded: RwSignal::new(BTreeMap::new()),
        wanted: StoredValue::new(BTreeSet::new()),
        asking: StoredValue::new(false),
    };
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |before: Option<Option<Id>>| {
        let now = user.get();
        if before.is_none() {
            // The first picture is asked for already.
            return now;
        }
        faces.wanted.update_value(BTreeSet::clear);
        faces.loaded.update(|loaded| {
            for picture in std::mem::take(loaded).into_values() {
                if let Picture::At(at) = picture {
                    let _ = Url::revoke_object_url(&at);
                }
            }
        });
        now
    });
    // One that couldn't be loaded gets another try with every new connection.
    let link = shell.link();
    let online = Memo::new(move |_| link.get() == Link::Online);
    Effect::new(move |_| {
        if online.get() {
            let failed = |loaded: &BTreeMap<Id, Picture>| {
                loaded.values().any(|picture| *picture == Picture::Drawn)
            };
            if faces.loaded.with_untracked(failed) {
                faces
                    .loaded
                    .update(|loaded| loaded.retain(|_, picture| *picture != Picture::Drawn));
            }
        }
    });
    faces
}

impl Faces {
    /// Tracks it, and loads it if nobody has yet.
    fn look(self, id: &Id) -> Picture {
        if let Some(picture) = self.loaded.with(|loaded| loaded.get(id).cloned()) {
            return picture;
        }
        self.wanted.update_value(|wanted| {
            wanted.insert(id.clone());
        });
        if !self.asking.get_value() {
            self.asking.set_value(true);
            set_timeout(move || spawn_local(self.ask_all()), GATHER);
        }
        Picture::Coming
    }

    async fn ask_all(self) {
        loop {
            let next = |wanted: &BTreeSet<Id>| wanted.iter().take(MAX_IDS).cloned().collect();
            let ids: Vec<Id> = self.wanted.with_value(next);
            if ids.is_empty() {
                break;
            }
            if self.ask(&ids).await {
                self.wanted
                    .update_value(|wanted| wanted.retain(|id| !ids.contains(id)));
            } else {
                pause(AGAIN).await;
            }
        }
        self.asking.set_value(false);
    }

    /// False if the server can't say it now.
    async fn ask(self, ids: &[Id]) -> bool {
        let user = self.shell.user();
        let own = user.get_untracked();
        let question = Files { ids: ids.to_vec() };
        let answer = self.shell.http().ask(&question).await;
        if user.with_untracked(|now| *now != own) {
            // Whoever is here now asks for themselves.
            return true;
        }
        let Ok(files) = answer else {
            return false;
        };
        self.loaded.update(|loaded| {
            for id in ids {
                let there = files.iter().any(|file| file.id == *id);
                let picture = if there {
                    Picture::Coming
                } else {
                    Picture::Drawn
                };
                loaded.insert(id.clone(), picture);
            }
        });
        for file in files {
            let own = own.clone();
            spawn_local(async move {
                let address = file.thumbnail_url.unwrap_or(file.url);
                let found = load(&address).await;
                if user.with_untracked(|now| *now != own) {
                    if let Some(at) = found {
                        let _ = Url::revoke_object_url(&at);
                    }
                    return;
                }
                self.loaded.update(|loaded| {
                    loaded.insert(file.id, found.map_or(Picture::Drawn, Picture::At));
                });
            });
        }
        true
    }
}

/// An address inside of this page, for as long as the page is open.
async fn load(address: &str) -> Option<String> {
    let answer = JsFuture::from(window().fetch_with_str(address))
        .await
        .ok()?;
    let answer: Response = answer.dyn_into().ok()?;
    if !answer.ok() {
        return None;
    }
    let blob = JsFuture::from(answer.blob().ok()?).await.ok()?;
    let blob: Blob = blob.dyn_into().ok()?;
    Url::create_object_url_with_blob(&blob).ok()
}

/// `which` is the uploaded one, if there is one. Nothing while nobody knows.
fn shown(
    seed: Signal<String>,
    which: impl Fn() -> Option<Option<Id>> + Send + Sync + 'static,
) -> AnyView {
    let near = RwSignal::new(false);
    let node = NodeRef::new();
    when_near(node, move || {
        near.try_set(true);
    });
    let faces = faces();
    // The address that couldn't be shown. Another one gets its own chance.
    let broken = RwSignal::new(None::<String>);
    let picture = Memo::new(move |_| {
        let picture = match which() {
            None => Picture::Coming,
            Some(None) => Picture::Drawn,
            Some(Some(id)) if near.get() => faces.look(&id),
            Some(Some(_)) => Picture::Coming,
        };
        match picture {
            Picture::At(at) if broken.with(|broken| broken.as_ref() == Some(&at)) => Picture::Drawn,
            picture => picture,
        }
    });
    let inside = move || match picture.get() {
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
    view! { <span node_ref=node>{inside}</span> }.into_any()
}

/// Fills the place of [`avatar`](aulora_web_ui::avatar).
pub fn paint(face: Face) -> AnyView {
    match face {
        Face::Person(user) => {
            let seed = Signal::stored(person(&user));
            let user = Id::new(user);
            let which = move || match &user {
                Some(user) => workspace().picture(user),
                None => Some(None),
            };
            shown(seed, which)
        }
        Face::Workspace => {
            let about = workspace().about();
            let seed = Signal::derive(move || {
                let seed = about.with(|about| about.as_ref().map(|about| about.icon_seed.clone()));
                seed.unwrap_or_default()
            });
            let logo = move || about.with(|about| about.as_ref().map(|about| about.logo.clone()));
            shown(seed, logo)
        }
        Face::Icon(seed) => view! { <span inner_html=drawn(&seed)></span> }.into_any(),
    }
}

/// The crate has no tables of letters here, because the browser has them.
fn drawn(seed: &str) -> String {
    if seed.is_ascii() {
        return svg(seed);
    }
    let seed = JsString::from(seed).normalize("NFC").to_lower_case();
    svg(&String::from(seed))
}

/// Runs `then` once, as soon as an element is on screen or nearly.
fn when_near(node: NodeRef<html::Span>, then: impl Fn() + 'static) {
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
