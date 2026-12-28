//! One call at its own address: who is in it, and the way in. The stage with
//! pictures will be here.
use crate::{
    desk::{Desk, desk},
    join::{administration, is_busy, leads_to_administration},
    text,
};
use aulora_api::calls::{Call, CallStatus, Participant};
use aulora_client_calls::{Target, stopped};
use aulora_web_shell::{Place, Route, Shell};
use leptos::{prelude::*, task::spawn_local};

pub fn page(shell: Shell, place: Place) -> AnyView {
    let desk = desk();
    let Route::Call(id) = place.route.get_untracked() else {
        return ().into_any();
    };
    let own = id.clone();
    let call = Memo::new(move |_| desk.read(|session| session.find(&own).cloned()).flatten());
    // A call that has ended is forgotten soon, so an old link leads nowhere.
    let unknown = RwSignal::new(false);
    let wanted = id.clone();
    let ready = Memo::new(move |_| desk.read(|_| ()).is_some());
    Effect::new(move |_| {
        // Also when it goes away while someone looks at it.
        if ready.get() && call.with(Option::is_none) {
            let wanted = wanted.clone();
            spawn_local(async move {
                let found = desk.ask(wanted).await;
                unknown.try_set(!found);
            });
        }
    });
    let title = Memo::new(move |_| {
        call.get()
            .map_or_else(|| "Call".to_owned(), |call| text::title(desk, &call))
    });
    Effect::new(move |_| {
        title.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let inside = {
        let id = id.clone();
        Memo::new(move |_| desk.read(|s| s.call().is_some_and(|call| call.id == id)) == Some(true))
    };
    let over = Memo::new(move |_| {
        call.with(|call| {
            call.as_ref()
                .is_some_and(|call| call.status == CallStatus::Ended)
        })
    });
    let known = Memo::new(move |_| call.with(Option::is_some));
    let off = Memo::new(move |_| desk.off());
    let was_stopped = {
        let id = id.clone();
        Memo::new(move |_| desk.read(|session| session.was_stopped(&id)) == Some(true))
    };
    let target = StoredValue::new(Target::Call(id));
    view! {
        <div class="page">
            <h1>{move || title.get()}</h1>
            {move || {
                if was_stopped.get() {
                    view! { <p>{move || stopped(off.get())}</p> }.into_any()
                } else if over.get() {
                    view! { <p>"This call has ended."</p> }.into_any()
                } else if known.get() {
                    people(desk, call).into_any()
                } else if unknown.get() {
                    view! {
                        <p>"This call doesn't exist, or you can't open it any more."</p>
                    }
                        .into_any()
                } else {
                    view! { <p role="status">"Loading…"</p> }.into_any()
                }
            }}
            {move || {
                off.get()
                    .filter(|off| !was_stopped.get() || leads_to_administration(desk, *off))
                    .map(|off| {
                        view! {
                            <p>
                                {(!was_stopped.get()).then(|| off.sentence())} " "
                                {leads_to_administration(desk, off).then(administration)}
                            </p>
                        }
                    })
            }}
            <Show when=move || {
                !inside.get() && !over.get() && known.get() && off.get().is_none()
            }>
                <p>
                    <button
                        class="button primary"
                        type="button"
                        disabled=move || is_busy(desk)
                        on:click=move |_| desk.join(target.get_value())
                    >
                        {move || if is_busy(desk) { "Joining…" } else { "Join" }}
                    </button>
                </p>
            </Show>
        </div>
    }
    .into_any()
}

fn people(desk: Desk, call: Memo<Option<Call>>) -> impl IntoView {
    let rows = move || call.with(|call| call.as_ref().map_or(vec![], |c| c.participants.clone()));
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
}

fn person(desk: Desk, row: Participant) -> impl IntoView {
    let me = desk.shell.user();
    let (user, guest) = (row.user.clone(), row.guest.clone());
    let own = {
        let user = user.clone();
        Memo::new(move |_| me.with(|me| me.as_ref() == Some(&user)))
    };
    let name = move || text::name(desk, &user, guest.as_ref());
    let state = if row.silenced {
        Some("Muted by a moderator")
    } else if row.media.deafened {
        Some("Deafened")
    } else if row.media.muted {
        Some("Muted")
    } else {
        None
    };
    let identity = row.identity;
    let speaking = Memo::new(move |_| desk.voices.with(|voices| voices.contains_key(&identity)));
    view! {
        <li class="row" class:speaking=move || speaking.get()>
            <span>{name} {move || own.get().then_some(" (you)")}</span>
            <span class="hint">
                {state} {move || (state.is_none() && speaking.get()).then_some("Speaking")}
            </span>
        </li>
    }
}
