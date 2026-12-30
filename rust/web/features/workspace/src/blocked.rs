//! People who are kept out of one channel, whatever their roles say.
use crate::{
    asked::{Asked, button},
    picker::find,
    workspace,
};
use aulora_api::{
    Id,
    access::{BlockUsers, Override, Permission, Target},
};
use aulora_web_ui::{For, Show};
use leptos::prelude::*;
use std::collections::BTreeSet;

fn out(overrides: &[Override]) -> BTreeSet<Id> {
    let own = overrides.iter().filter_map(|one| match &one.target {
        Target::Member(id) if one.deny.contains(Permission::ViewChannel) => Some(id.clone()),
        _ => None,
    });
    own.collect()
}

/// They are among the exceptions of the channel, which `found` has for every section that shows them.
#[component]
pub(crate) fn Blocked(channel: Id, found: Asked<Vec<Override>>) -> impl IntoView {
    let channel = StoredValue::new(channel);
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
        found.run(command);
    };
    let named = move || {
        let all = people.get().unwrap_or_default().into_iter();
        let all = all.map(|id| (workspace().name(&id), id));
        all.collect::<Vec<_>>()
    };
    let row = move |(name, id): (String, Id)| {
        let back = button("Let them in again", name.clone(), move || {
            set(id.clone(), false);
        });
        crate::asked::row(name, "", back)
    };
    view! {
        <section aria-labelledby="blocked-title">
            <h3 id="blocked-title">"Kept out"</h3>
            <p class="hint">"They can't see this channel, whatever their roles allow."</p>
            <Show when=move || people.with(|people| people.as_ref().is_some_and(BTreeSet::is_empty))>
                <p>"Nobody."</p>
            </Show>
            <ul role="list" class="rows">
                // The others stay, so that a click on one of them isn't lost when one goes.
                <For each=named key=Clone::clone children=row />
            </ul>
            {find("Keep someone out", "", Callback::new(move |id| set(id, true)))}
        </section>
    }
}
