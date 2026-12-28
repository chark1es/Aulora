//! Drawing attachments: pictures, sound and films in place, and everything else
//! by its name.
use crate::{Found, Known, Shown, known, pages, save, size_text};
use aulora_api::{
    Id,
    attachments::{Attachment, Get as GetAttachments, MAX_IDS},
    files::PageSource,
};
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{Dialog, For, Show};
use leptos::{
    ev::{ErrorEvent, Event},
    prelude::*,
    task::spawn_local,
};
use std::time::Duration;
use web_sys::HtmlMediaElement;

/// The ones of a whole screen are asked for together.
const GATHER: Duration = Duration::from_millis(30);
const AGAIN: Duration = Duration::from_secs(5);
/// After the first try, which can come from an address that has ended. The server may only be
/// busy with the other pictures of the same channel.
const BUSY: Duration = Duration::from_secs(2);
const TRIES: u8 = 3;
/// What fails after so long fails for another reason: the address has ended once more.
const LASTED_MS: u64 = 60 * 1000;
/// An address ends after five minutes.
const FRESH_MS: u64 = 4 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Picture,
    Sound,
    Film,
    Other,
}

/// What every browser shows, and the server sends as what it is.
fn kind(file: &Attachment) -> Kind {
    match file.mime.as_deref().unwrap_or_default() {
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif" => Kind::Picture,
        mime if mime.starts_with("audio/") => Kind::Sound,
        mime if mime.starts_with("video/") => Kind::Film,
        _ => Kind::Other,
    }
}

fn is_pdf(file: &Attachment) -> bool {
    file.mime.as_deref() == Some("application/pdf")
}

fn name(file: &Attachment) -> String {
    file.name
        .clone()
        .unwrap_or_else(|| "A file without a name".into())
}

/// How wide a picture is drawn, in 24 by 20 rem at most, as the style says. Until it is here
/// it has no size of its own. Then it would push away what is below it, perhaps from under a
/// finger that has just touched it.
fn room((width, height): &(String, String)) -> Option<String> {
    let (width, height) = (width.parse::<u64>().ok()?, height.parse::<u64>().ok()?);
    let tall = width.checked_mul(2_000)?.checked_div(height)?;
    let (whole, rest) = (tall / 100, tall % 100);
    Some(format!("min({width}px, 24rem, {whole}.{rest:02}rem)"))
}

/// `1280x720`.
fn dimensions(file: &Attachment) -> Option<(String, String)> {
    let (width, height) = file.dimensions.as_deref()?.split_once('x')?;
    let whole = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    (whole(width) && whole(height)).then(|| (width.to_owned(), height.to_owned()))
}

impl Known {
    fn want(self, id: &Id) {
        if self.found.with_untracked(|found| found.contains_key(id)) {
            return;
        }
        self.wanted.update_value(|wanted| {
            wanted.insert(id.clone());
        });
        if !self.asking.get_value() {
            self.asking.set_value(true);
            set_timeout(move || spawn_local(self.ask_all()), GATHER);
        }
    }

    async fn ask_all(self) {
        loop {
            let ids: Vec<Id> = self
                .wanted
                .with_value(|wanted| wanted.iter().take(MAX_IDS).cloned().collect());
            if ids.is_empty() {
                break;
            }
            if self.ask(ids.clone()).await {
                self.wanted
                    .update_value(|wanted| wanted.retain(|id| !ids.contains(id)));
            } else {
                pause(AGAIN).await;
            }
        }
        self.asking.set_value(false);
    }

    /// False if the server can't say it now.
    async fn ask(self, ids: Vec<Id>) -> bool {
        let user = self.shell.user();
        let own = user.get_untracked();
        let answer = self
            .shell
            .http()
            .ask(&GetAttachments { ids: ids.clone() })
            .await;
        if user.with_untracked(|now| *now != own) {
            // Whoever is here now asks for themselves.
            return true;
        }
        let Ok(files) = answer else {
            return false;
        };
        let at = self.shell.live().clock();
        self.found.update(|found| {
            for id in ids {
                let file = files.iter().find(|file| file.id == id).cloned();
                found.insert(id, Found { at, file });
            }
        });
        true
    }

    /// The attachment with an address that still works.
    async fn fresh(self, id: &Id) -> Option<Attachment> {
        let held = |known: Self| {
            known
                .found
                .with_untracked(|found| found.get(id).cloned())
                .filter(|found| known.shell.live().clock() < found.at + FRESH_MS)
        };
        if held(self).is_none() {
            self.ask(vec![id.clone()]).await;
        }
        held(self)?.file
    }

    fn save(self, id: Id) {
        spawn_local(async move {
            let Some(file) = self.fresh(&id).await else {
                self.shell
                    .tell("This file can't be loaded now, or it isn't there any more.");
                return;
            };
            save(&file.url, &name(&file));
        });
    }
}

/// Draws the attachments that are in the context.
pub fn draw(_: Shell) -> AnyView {
    let Some(Shown { ids, remove }) = use_context::<Shown>() else {
        return ().into_any();
    };
    let known = known();
    Effect::new(move |_| {
        for id in ids.get() {
            known.want(&id);
        }
    });
    let opened = RwSignal::new(None::<Id>);
    view! {
        <ul role="list" class="attachments" aria-label="Files">
            <For
                each=move || ids.get()
                key=Clone::clone
                children=move |id: Id| {
                    let found = {
                        let id = id.clone();
                        Memo::new(move |_| {
                            known.found.with(|all| all.get(&id).map(|one| one.file.is_some()))
                        })
                    };
                    let id = StoredValue::new(id);
                    // It isn't drawn again when it only gets a new address: a film
                    // would begin anew.
                    let shown = move || match found.get() {
                        None => view! { <span class="hint">"Loading…"</span> }.into_any(),
                        Some(false) => {
                            view! {
                                <span class="gone">"This file isn't there any more."</span>
                                {removal(id.get_value(), "this file", remove)}
                            }
                                .into_any()
                        }
                        Some(true) => {
                            let file = known
                                .found
                                .with_untracked(|all| all.get(&id.get_value())?.file.clone());
                            file.map(|file| one(known, file, opened, remove)).into_any()
                        }
                    };
                    view! { <li>{shown}</li> }
                }
            />
        </ul>
        <Large known opened />
    }
    .into_any()
}

fn removal(id: Id, name: &str, remove: Option<Callback<Id>>) -> Option<AnyView> {
    let remove = remove?;
    let label = format!("Remove {name}");
    let button = view! {
        <button
            class="link"
            type="button"
            aria-label=label
            on:click=move |_| remove.run(id.clone())
        >
            "Remove"
        </button>
    };
    Some(button.into_any())
}

fn one(
    known: Known,
    file: Attachment,
    opened: RwSignal<Option<Id>>,
    remove: Option<Callback<Id>>,
) -> AnyView {
    let id = StoredValue::new(file.id.clone());
    let kind = kind(&file);
    let opens = is_pdf(&file);
    let title = StoredValue::new(name(&file));
    let size = size_text(file.size);
    let sides = StoredValue::new(dimensions(&file));
    let small = file.thumbnail_url.filter(|_| kind == Kind::Picture);
    let has_small = small.is_some();
    let source = RwSignal::new(small.unwrap_or(file.url));
    // Its address has ended, or this browser can't show it. One more try tells.
    let tries = StoredValue::new(0_u8);
    let tried_at = StoredValue::new(0_u64);
    let broken = RwSignal::new(false);
    let renew = move || {
        let now = known.shell.live().clock();
        if now > tried_at.get_value() + LASTED_MS {
            tries.set_value(0);
        }
        tried_at.set_value(now);
        tries.update_value(|tries| *tries += 1);
        let tried = tries.get_value();
        if tried > TRIES {
            broken.set(true);
            return;
        }
        let id = id.get_value();
        spawn_local(async move {
            if tried > 1 {
                pause(BUSY * u32::from(tried - 1)).await;
            }
            known.ask(vec![id.clone()]).await;
            let now = known.found.with_untracked(|all| all.get(&id)?.file.clone());
            if source.is_disposed() {
                return;
            }
            let address = now.and_then(|now| {
                if has_small {
                    now.thumbnail_url
                } else {
                    Some(now.url)
                }
            });
            match address {
                Some(address) => source.set(address),
                None => broken.set(true),
            }
        });
    };
    let picture = move || {
        let room = sides.with_value(|sides| sides.as_ref().and_then(room));
        let room = room.unwrap_or_else(|| "auto".into());
        let (width, height) = sides.get_value().unzip();
        view! {
            <button
                class="picture"
                type="button"
                aria-haspopup="dialog"
                aria-label=title.with_value(|title| format!("Open {title}"))
                on:click=move |_| opened.set(Some(id.get_value()))
            >
                <img
                    src=move || source.get()
                    alt=""
                    width=width
                    height=height
                    style:width=room
                    loading="lazy"
                    on:error=move |_| renew()
                />
            </button>
        }
        .into_any()
    };
    // A film or a sound goes on where it was, with the new address. The browser begins at 0 with
    // each one and stands still, and before it knows the length there is no other place.
    let resume = StoredValue::new(None::<f64>);
    let again = move |event: ErrorEvent| {
        let player: HtmlMediaElement = event_target(&event);
        // Until the next one is here, it says nothing about the one that played.
        if resume.with_value(Option::is_none) {
            resume.set_value(Some(player.current_time()));
            player.set_autoplay(!player.paused());
        }
        renew();
    };
    let goes_on = move |event: Event| {
        if let Some(at) = resume.try_update_value(Option::take).flatten() {
            event_target::<HtmlMediaElement>(&event).set_current_time(at);
        }
    };
    let sound = move || {
        view! {
            <audio
                controls=true
                preload="metadata"
                aria-label=title.get_value()
                src=move || source.get()
                on:error=again
                on:loadedmetadata=goes_on
            ></audio>
        }
        .into_any()
    };
    let film = move || {
        view! {
            <video
                controls=true
                playsinline=true
                preload="metadata"
                aria-label=title.get_value()
                src=move || source.get()
                on:error=again
                on:loadedmetadata=goes_on
            ></video>
        }
        .into_any()
    };
    let named = title.get_value();
    view! {
        <Show when=move || kind != Kind::Other && !broken.get()>
            {move || match kind {
                Kind::Picture => picture(),
                Kind::Sound => sound(),
                Kind::Film => film(),
                Kind::Other => ().into_any(),
            }}
        </Show>
        <div class="file">
            <span class="file-name">{named.clone()}</span>
            <span class="hint">{size}</span>
            {opens
                .then(|| {
                    view! {
                        <button
                            class="link"
                            type="button"
                            aria-haspopup="dialog"
                            aria-label=format!("Open {named}")
                            on:click=move |_| opened.set(Some(id.get_value()))
                        >
                            "Open"
                        </button>
                    }
                })}
            <button
                class="link"
                type="button"
                aria-label=format!("Save {named}")
                on:click=move |_| known.save(id.get_value())
            >
                "Save"
            </button>
            {removal(id.get_value(), &named, remove)}
        </div>
    }
    .into_any()
}

/// One picture in the size of the page or in its own, or the pages of a PDF.
#[component]
fn Large(known: Known, opened: RwSignal<Option<Id>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let shown = RwSignal::new(None::<Attachment>);
    let whole = RwSignal::new(false);
    let problem = RwSignal::new(false);
    let tries = StoredValue::new(0_u8);
    let is_open = move |id: &Id| opened.try_get_untracked().flatten().as_ref() == Some(id);
    Effect::new(move |_| {
        let Some(id) = opened.get() else { return };
        shown.set(None);
        whole.set(false);
        problem.set(false);
        tries.set_value(0);
        open.set(true);
        spawn_local(async move {
            let found = known.fresh(&id).await;
            // Another one can be open by now.
            if is_open(&id) {
                problem.set(found.is_none());
                shown.set(found);
            }
        });
    });
    // As for the small one in its message.
    let renew = move |id: Id| {
        tries.update_value(|tries| *tries += 1);
        let tried = tries.get_value();
        if tried > TRIES {
            problem.set(true);
            return;
        }
        spawn_local(async move {
            pause(BUSY * u32::from(tried)).await;
            if !is_open(&id) {
                return;
            }
            known.ask(vec![id.clone()]).await;
            if is_open(&id) {
                let found = known.found.with_untracked(|all| all.get(&id)?.file.clone());
                problem.set(found.is_none());
                shown.set(found);
            }
        });
    };
    Effect::new(move |_| {
        if !open.get() {
            opened.set(None);
        }
    });
    let title = Signal::derive(move || {
        shown.with(|shown| shown.as_ref().map_or_else(|| "File".into(), name))
    });
    let picture = move || {
        let file = shown.get()?;
        if is_pdf(&file) {
            let of = PageSource::Attachment {
                attachment: file.id,
            };
            return Some(pages(Signal::stored(Some(of))));
        }
        let id = StoredValue::new(file.id.clone());
        let alt = name(&file);
        let picture = view! {
            <div class="large" class:whole=move || whole.get() tabindex="0" role="group" aria-label="Picture">
                <img src=file.url alt=alt on:error=move |_| renew(id.get_value()) />
            </div>
            <div class="actions">
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || whole.get().to_string()
                    on:click=move |_| whole.update(|whole| *whole = !*whole)
                >
                    "Full size"
                </button>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| known.save(id.get_value())
                >
                    "Save"
                </button>
            </div>
        };
        Some(picture.into_any())
    };
    view! {
        <Dialog open title>
            <Show when=move || shown.with(Option::is_none) && !problem.get()>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=move || problem.get()>
                <p class="problem" role="alert">
                    "This file can't be loaded now, or it isn't there any more."
                </p>
            </Show>
            {picture}
        </Dialog>
    }
}
