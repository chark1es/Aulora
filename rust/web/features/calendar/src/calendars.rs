//! Which calendars are shown.
use crate::{face::Face, page::accounts};
use aulora_api::calendar::{Calendar, LIMITED_NOTICE, Role, Select};
use aulora_web_identity::run;
use aulora_web_ui::{For, Show, Toggle};
use leptos::prelude::*;

pub fn settings(face: Face, open: RwSignal<bool>) -> AnyView {
    let one = move |one: Calendar| {
        let id = one.id.clone();
        let own = one.id.clone();
        let find = move |read: fn(&Calendar) -> bool| {
            face.calendars.with(|all| {
                let mut all = all.iter().flatten();
                all.find(|one| one.id == own).is_some_and(read)
            })
        };
        let find = StoredValue::new(find);
        let on = Signal::derive(move || find.with_value(|find| find(|one| one.selected)));
        let new =
            move || find.with_value(|find| find(|one| one.selected && one.synced_at.is_none()));
        let needs = move || find.with_value(|find| find(|one| one.needs_access));
        let busy = move || {
            let is = |one: &Calendar| one.selected && one.role == Role::FreeBusy;
            find.with_value(|find| find(is))
        };
        let limited = move || {
            let is = |one: &Calendar| one.selected && one.synced_at.is_some() && one.limited;
            find.with_value(|find| find(is))
        };
        view! {
            <li>
                <Toggle
                    label=one.name.clone()
                    checked=on
                    on_change=Callback::new(move |selected: bool| {
                        let calendar = id.clone();
                        run(face.shell, Select { calendar, selected }, move |()| face.refresh());
                    })
                />
                <Show when=needs>
                    <p class="hint">"Connect Google Calendar again to see when others are busy."</p>
                </Show>
                <Show when=busy>
                    <p class="hint">"It only says when somebody is busy."</p>
                </Show>
                <Show when=new>
                    <p class="hint">"It is being read from Google for the first time."</p>
                </Show>
                <Show when=limited>
                    <p class="hint">{LIMITED_NOTICE}</p>
                </Show>
            </li>
        }
    };
    let all = move || face.calendars.get().unwrap_or_default();
    view! {
        <ul role="list" class="stack" aria-label="Calendars">
            <For each=all key=|one| (one.id.clone(), one.name.clone()) let(calendar)>
                {one(calendar)}
            </For>
        </ul>
        <p on:click=move |_| open.set(false)>{accounts("Connected accounts")}</p>
    }
    .into_any()
}
