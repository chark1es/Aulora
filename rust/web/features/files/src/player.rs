//! A film or a sound, in the player that the browser has. It asks the server for the parts that
//! it needs, so it begins before all of it is here.
use aulora_api::{Id, files::Content};
use aulora_web_shell::{Shell, failed};
use aulora_web_ui::Show;
use leptos::{html, prelude::*, task::spawn_local};

/// An address ends after a few minutes. If one that is newer than this doesn't play, the reason is
/// another one, and the next address wouldn't either.
const FRESH_MS: u64 = 60 * 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Film,
    Sound,
}

/// `address` is that of this version.
pub fn player(
    shell: Shell,
    (file, revision): (Id, i64),
    address: String,
    named: String,
    kind: Kind,
) -> AnyView {
    let (file, named) = (StoredValue::new(file), StoredValue::new(named));
    let (source, broken) = (RwSignal::new(address), RwSignal::new(false));
    // Nobody could say a new address.
    let lost = RwSignal::new(false);
    let renewed = StoredValue::new(None::<u64>);
    // Where a new address goes on.
    let resume = StoredValue::new(None::<f64>);
    let film = NodeRef::<html::Video>::new();
    let sound = NodeRef::<html::Audio>::new();
    // Where it is, and whether it plays.
    let state = move || {
        let film = film.get_untracked();
        let sound = sound.get_untracked();
        film.map(|it| (it.current_time(), !it.paused()))
            .or_else(|| sound.map(|it| (it.current_time(), !it.paused())))
    };
    // Another address stops it, so it goes on by itself only if it played.
    let played = StoredValue::new(false);
    let renew = move || {
        let file = file.get_value();
        spawn_local(async move {
            let found = shell.http().ask(&Content { file, revision }).await;
            if source.is_disposed() {
                return;
            }
            lost.set(found.is_err());
            let Ok(address) = found else { return };
            renewed.set_value(Some(shell.live().clock()));
            if let Some(film) = film.get_untracked() {
                film.set_autoplay(played.get_value());
            }
            if let Some(sound) = sound.get_untracked() {
                sound.set_autoplay(played.get_value());
            }
            source.set(address);
        });
    };
    let again = move || {
        let Some((at, plays)) = state() else { return };
        let now = shell.live().clock();
        if renewed
            .get_value()
            .is_some_and(|last| now < last + FRESH_MS)
        {
            broken.set(true);
            return;
        }
        resume.set_value(Some(at));
        played.set_value(plays);
        renew();
    };
    // Before that there is nothing to look for a place in.
    let goes_on = move || {
        let Some(at) = resume.get_value() else { return };
        resume.set_value(None);
        if let Some(film) = film.get_untracked() {
            film.set_current_time(at);
        }
        if let Some(sound) = sound.get_untracked() {
            sound.set_current_time(at);
        }
    };
    let drawn = move || match kind {
        Kind::Film => view! {
            <video
                controls=true
                playsinline=true
                preload="metadata"
                aria-label=named.get_value()
                node_ref=film
                src=move || source.get()
                on:error=move |_| again()
                on:loadedmetadata=move |_| goes_on()
            ></video>
        }
        .into_any(),
        Kind::Sound => view! {
            <audio
                controls=true
                preload="metadata"
                aria-label=named.get_value()
                node_ref=sound
                src=move || source.get()
                on:error=move |_| again()
                on:loadedmetadata=move |_| goes_on()
            ></audio>
        }
        .into_any(),
    };
    let why = move || {
        let is_lost = lost.get();
        is_lost.then(|| "This can't be played now.".to_owned())
    };
    view! {
        <Show when=move || !broken.get()>{drawn}</Show>
        {failed(shell, why, renew)}
        <p class="problem" role="alert">
            {move || {
                broken.get().then_some("This can't be played here now. Save the file to open it.")
            }}
        </p>
    }
    .into_any()
}
