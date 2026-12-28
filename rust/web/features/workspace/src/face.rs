//! Pictures of people and of the workspace, wherever a name stands.
use crate::workspace;
use aulora_api::{
    Id,
    // Its own name would hide the `Get` of Leptos.
    attachments::{Get as Files, MAX_IDS},
};
use aulora_client_avatars::person;
use aulora_web_client::Link;
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{Avatar, Picture, when_near};
use leptos::{prelude::*, task::spawn_local};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Response, Url};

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

fn faces() -> Faces {
    FACES.get().expect("begin ran first")
}

pub(crate) fn begin(shell: Shell) {
    let faces = Faces {
        shell,
        loaded: RwSignal::new(BTreeMap::new()),
        wanted: StoredValue::new(BTreeSet::new()),
        asking: StoredValue::new(false),
    };
    FACES.set(Some(faces));
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        user.track();
        faces.wanted.update_value(BTreeSet::clear);
        faces.loaded.update(|loaded| {
            for picture in std::mem::take(loaded).into_values() {
                if let Picture::At(at) = picture {
                    let _ = Url::revoke_object_url(&at);
                }
            }
        });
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
    size: u32,
    square: bool,
) -> AnyView {
    let near = RwSignal::new(false);
    let node = NodeRef::new();
    when_near(node, move || {
        near.try_set(true);
    });
    let picture = Memo::new(move |_| match which() {
        None => Picture::Coming,
        Some(None) => Picture::Drawn,
        Some(Some(id)) if near.get() => faces().look(&id),
        Some(Some(_)) => Picture::Coming,
    });
    view! { <Avatar seed picture size square node /> }.into_any()
}

/// Somebody's picture, to stand beside their name. `size` is in pixels.
pub fn face(user: &Id, size: u32) -> AnyView {
    let seed = person(user.as_str());
    let user = user.clone();
    let seed = Signal::stored(seed);
    shown(seed, move || workspace().picture(&user), size, false)
}

/// The workspace's logo, or its generated icon.
pub fn emblem(size: u32) -> AnyView {
    let about = workspace().about();
    let seed = Signal::derive(move || {
        let seed = about.with(|about| about.as_ref().map(|about| about.icon_seed.clone()));
        seed.unwrap_or_default()
    });
    let logo = move || about.with(|about| about.as_ref().map(|about| about.logo.clone()));
    shown(seed, logo, size, true)
}
