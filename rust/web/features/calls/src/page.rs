//! One call at its own address: who is in it, and the way in. The stage with
//! pictures will be here.
use crate::{
    desk::{Desk, desk, on_change},
    join::{administration, is_busy, leads_to_administration},
    text,
};
use aulora_api::{
    Id,
    calls::{CallStatus, Participant},
};
use aulora_client_calls::{Off, Target, stopped};
use aulora_web_shell::{Place, Route, Shell};
use aulora_web_ui::{For, Show};
use leptos::{prelude::*, task::spawn_local};

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Loading,
    Unknown,
    People,
    Over,
    /// The server stopped it, because there are no calls any more.
    Stopped,
}

pub fn page(shell: Shell, place: Place) -> AnyView {
    let desk = desk();
    let Route::Call(id) = place.route.get_untracked() else {
        return ().into_any();
    };
    let id = StoredValue::new(id);
    let call = move || {
        desk.read(|session| id.with_value(|id| session.find(id).cloned()))
            .flatten()
    };
    // A call that has ended is forgotten soon, so an old link leads nowhere.
    let unknown = RwSignal::new(false);
    let missing = Memo::new(move |_| {
        desk.read(|session| id.with_value(|id| session.find(id).is_none())) == Some(true)
    });
    on_change(move || {
        // Also when it goes away while someone looks at it.
        if missing.get() {
            spawn_local(async move {
                let found = desk.ask(id.get_value()).await;
                unknown.try_set(!found);
            });
        }
    });
    let title =
        Memo::new(move |_| call().map_or_else(|| "Call".to_owned(), |c| text::title(desk, &c)));
    on_change(move || {
        title.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let shown = Memo::new(move |_| {
        let was_stopped = desk.read(|session| id.with_value(|id| session.was_stopped(id)));
        match call() {
            _ if was_stopped == Some(true) => Shown::Stopped,
            Some(call) if call.status == CallStatus::Ended => Shown::Over,
            Some(_) => Shown::People,
            None if unknown.get() => Shown::Unknown,
            None => Shown::Loading,
        }
    });
    let is_stopped = move || shown.get() == Shown::Stopped;
    // The page says it already where the call was stopped.
    let sentence = move || {
        let off = desk.off().filter(|_| !is_stopped());
        off.map_or("", Off::sentence).to_owned()
    };
    let admin = move || {
        desk.off()
            .is_some_and(|off| leads_to_administration(desk, off))
    };
    let joinable = move || {
        let inside = desk
            .read(|session| id.with_value(|id| session.call().is_some_and(|call| call.id == *id)));
        let goes_on = call().is_some_and(|call| call.status != CallStatus::Ended);
        inside != Some(true) && goes_on && desk.off().is_none()
    };
    view! {
        <div class="page">
            <h1>{move || title.get()}</h1>
            {move || match shown.get() {
                Shown::Stopped => {
                    view! { <p>{move || stopped(desk.off()).to_owned()}</p> }.into_any()
                }
                Shown::Over => view! { <p>"This call has ended."</p> }.into_any(),
                Shown::People => people(desk, id),
                Shown::Unknown => {
                    view! { <p>"This call doesn't exist, or you can't open it any more."</p> }
                        .into_any()
                }
                Shown::Loading => view! { <p role="status">"Loading…"</p> }.into_any(),
            }}
            <Show when=move || desk.off().is_some() && (!is_stopped() || admin())>
                <p>{move || sentence()} " " <Show when=admin>{administration()}</Show></p>
            </Show>
            <Show when=joinable>
                <p>
                    <button
                        class="button primary"
                        type="button"
                        disabled=move || is_busy(desk)
                        on:click=move |_| desk.join(Target::Call(id.get_value()))
                    >
                        {move || String::from(if is_busy(desk) { "Joining…" } else { "Join" })}
                    </button>
                </p>
            </Show>
        </div>
    }
    .into_any()
}

fn people(desk: Desk, id: StoredValue<Id>) -> AnyView {
    let rows = move || {
        desk.read(|session| {
            let call = id.with_value(|id| session.find(id));
            call.map_or(vec![], |call| call.participants.clone())
        })
        .unwrap_or_default()
    };
    let key = |row: &Participant| {
        let media = row.media;
        (
            row.user.clone(),
            row.generation,
            media.muted,
            media.deafened,
            row.silenced,
        )
    };
    view! {
        <ul role="list" class="rows" aria-label="In the call">
            <For each=rows key let(row)>
                {person(desk, row)}
            </For>
        </ul>
    }
    .into_any()
}

fn person(desk: Desk, row: Participant) -> AnyView {
    let me = desk.shell.user();
    let state = if row.silenced {
        "Muted by a moderator"
    } else if row.media.deafened {
        "Deafened"
    } else if row.media.muted {
        "Muted"
    } else {
        ""
    };
    let (user, guest, identity) = (row.user, row.guest, row.identity);
    let speaking = Memo::new(move |_| desk.voices.with(|voices| voices.contains_key(&identity)));
    let name = move || {
        let own = me.with(|me| me.as_ref() == Some(&user));
        let name = text::name(desk, &user, guest.as_ref());
        if own { format!("{name} (you)") } else { name }
    };
    view! {
        <li class="row" class:speaking=move || speaking.get()>
            <span>{move || name()}</span>
            <span class="hint">
                {move || {
                    let speaks = state.is_empty() && speaking.get();
                    String::from(if speaks { "Speaking" } else { state })
                }}
            </span>
        </li>
    }
    .into_any()
}
