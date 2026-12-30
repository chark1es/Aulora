//! People who are kept out of one channel, whatever their roles say.
use crate::{
    asked::{Asked, button},
    picker::find,
    workspace,
};
use aulora_api::{
    Id,
    access::{BlockUsers, GetOverrides, Override, Permission, Scope, Target},
};
use aulora_web_ui::Show;
use leptos::prelude::*;
use std::collections::BTreeSet;

fn out(overrides: &[Override]) -> BTreeSet<Id> {
    let own = overrides.iter().filter_map(|one| match &one.target {
        Target::Member(id) if one.deny.contains(Permission::ViewChannel) => Some(id.clone()),
        _ => None,
    });
    own.collect()
}

/// `changed` runs after every change, because the exceptions of the channel are
/// others then.
#[component]
pub(crate) fn Blocked(channel: Id, changed: Callback<()>) -> impl IntoView {
    let scope = Scope::Channel(channel.clone());
    let channel = StoredValue::new(channel);
    let found = Asked::new(workspace().shell(), GetOverrides { scope });
    let people = Memo::new(move |_| found.with(|found| out(found)));
    // Only what changes, so that nobody else's change of the last minutes is lost.
    let set = move |user: Id, keep_out: bool| {
        let (block, unblock) = match keep_out {
            true => (vec![user], vec![]),
            false => (vec![], vec![user]),
        };
        let command = BlockUsers {
            channel: channel.get_value(),
            block,
            unblock,
        };
        found.then(command, move |()| {
            changed.try_run(());
        });
    };
    let rows = move || {
        let all = people.get().unwrap_or_default().into_iter();
        let row = move |id: Id| {
            let name = workspace().name(&id);
            let back = button("Let them in again", name.clone(), move || {
                set(id.clone(), false);
            });
            crate::asked::row(name, "", back)
        };
        all.map(row).collect_view()
    };
    view! {
        <section aria-labelledby="blocked-title">
            <h3 id="blocked-title">"Kept out"</h3>
            <p class="hint">"They can't see this channel, whatever their roles allow."</p>
            {found.state()}
            <Show when=move || people.with(|people| people.as_ref().is_some_and(BTreeSet::is_empty))>
                <p>"Nobody."</p>
            </Show>
            <ul role="list" class="rows">
                {rows}
            </ul>
            {find("Keep someone out", "", Callback::new(move |id| set(id, true)))}
        </section>
    }
}
