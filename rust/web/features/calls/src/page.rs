//! One call at its own address: the stage for whoever is in it, and otherwise who
//! is there and the way in.
use crate::{
    desk::{Desk, desk, on_change},
    join::{administration, is_busy, leads_to_administration},
    person::Manage,
    stage::Opened,
    text,
};
use aulora_api::{
    Id,
    calls::{CallStatus, Participant},
};
use aulora_client_calls::{Off, Target, stopped};
use aulora_web_shell::{Part, Place, Route, Shell, piece};
use aulora_web_ui::{For, Show};
use leptos::{prelude::*, task::spawn_local};

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Loading,
    Unknown,
    People,
    /// This person is in it.
    Stage,
    Over,
    /// The server stopped it, because there are no calls any more.
    Stopped,
}

pub fn page(shell: Shell, place: Place, stage: Part, moderate: Part) -> AnyView {
    let desk = desk();
    let Route::Call(id) = place.route.get_untracked() else {
        return ().into_any();
    };
    let id = StoredValue::new(id);
    let visible = place.visible;
    let manage = Manage::new(id);
    // Once somebody wanted something of it, it stays.
    let moderates =
        Memo::new(move |was: Option<&bool>| was == Some(&true) || manage.is_asked(desk));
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
            let id = id.get_value();
            spawn_local(async move {
                let found = desk.ask(id).await;
                unknown.try_set(!found);
            });
        }
    });
    let title =
        Memo::new(move |_| call().map_or_else(|| "Call".to_owned(), |c| text::title(desk, &c)));
    on_change(move || {
        title.with(|_| ());
        if visible.get() {
            shell.retitle();
        }
    });
    let shown = Memo::new(move |_| {
        let was_stopped = desk.read(|session| id.with_value(|id| session.was_stopped(id)));
        match call() {
            _ if was_stopped == Some(true) => Shown::Stopped,
            Some(call) if call.status == CallStatus::Ended => Shown::Over,
            Some(call) if desk.is_inside(&call.id) => Shown::Stage,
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
        let inside = id.with_value(|id| desk.is_inside(id));
        let goes_on = call().is_some_and(|call| call.status != CallStatus::Ended);
        !inside && goes_on && desk.off().is_none()
    };
    // Only whoever is in the call has it beside the stage.
    let readable = move || {
        let runs = call().and_then(|call| call.transcript);
        runs.filter(|_| shown.get() == Shown::Stage && (desk.facts.reads)())
    };
    let beside = Memo::new(move |_| readable().filter(|_| desk.along.get()));
    let can_end = move || {
        matches!(shown.get(), Shown::People | Shown::Stage) && id.with_value(|id| desk.may_end(id))
    };
    view! {
        <div class="page">
            <h1>{move || title.get()}</h1>
            <Show when=move || readable().is_some()>
                <p>
                    <button
                        class="button"
                        type="button"
                        aria-pressed=move || desk.along.get().to_string()
                        on:click=move |_| desk.along.update(|along| *along = !*along)
                    >
                        "Text of the call"
                    </button>
                </p>
            </Show>
            <div class:beside=move || beside.with(Option::is_some)>
                // Under its button, where a narrow screen shows it without scrolling.
                {move || beside.get().map(|id| untrack(|| (desk.facts.text)(id)))}
                {move || match shown.get() {
                    Shown::Stopped => {
                        view! { <p>{move || stopped(desk.off()).to_owned()}</p> }.into_any()
                    }
                    Shown::Over => view! { <p>"This call has ended."</p> }.into_any(),
                    Shown::People => people(desk, id, manage),
                    Shown::Stage => {
                        provide_context(Opened { call: id, visible, manage });
                        piece(shell, stage, "stage")
                    }
                    Shown::Unknown => {
                        view! { <p>"This call doesn't exist, or you can't open it any more."</p> }
                            .into_any()
                    }
                    Shown::Loading => view! { <p role="status">"Loading…"</p> }.into_any(),
                }}
            </div>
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
            <Show when=can_end>
                <p>
                    <button class="button danger" type="button" on:click=move |_| manage.ending.set(true)>
                        "End for everyone…"
                    </button>
                </p>
            </Show>
            {move || {
                moderates
                    .get()
                    .then(|| {
                        provide_context(manage);
                        piece(shell, moderate, "stack")
                    })
            }}
        </div>
    }
    .into_any()
}

fn people(desk: Desk, id: StoredValue<Id>, manage: Manage) -> AnyView {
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
                {person(desk, row, manage)}
            </For>
        </ul>
    }
    .into_any()
}

fn person(desk: Desk, row: Participant, manage: Manage) -> AnyView {
    let me = desk.shell.user();
    let row = StoredValue::new(row);
    let name = move || {
        row.with_value(|row| {
            let own = me.with(|me| me.as_ref() == Some(&row.user));
            let name = text::name(desk, &row.user, row.guest.as_ref());
            if own { format!("{name} (you)") } else { name }
        })
    };
    view! {
        <li class="row">
            <span>{move || name()}</span>
            <span class="answers">
                <span class="hint">{move || row.with_value(|row| text::state(desk, row))}</span>
                {manage.button(desk, move || Some(row.get_value()))}
            </span>
        </li>
    }
    .into_any()
}
