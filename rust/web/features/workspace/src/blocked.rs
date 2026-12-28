//! People who are kept out of one channel, whatever their roles say.
use crate::{asked::button, picker::find, workspace};
use aulora_api::{
    Failure, Id,
    access::{BlockUsers, GetOverrides, Override, Permission, Scope, Target},
};
use aulora_web_identity::act;
use aulora_web_ui::Show;
use leptos::{prelude::*, task::spawn_local};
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
    let shell = workspace().shell();
    let channel = StoredValue::new(channel);
    let people = RwSignal::new(None::<BTreeSet<Id>>);
    let problem = RwSignal::new(None::<String>);
    let read = move || async move {
        let scope = Scope::Channel(channel.get_value());
        let found = shell.http().ask(&GetOverrides { scope }).await;
        found.map(|found| out(&found))
    };
    let show = move |found: Result<BTreeSet<Id>, Failure>| match found {
        Ok(found) => {
            problem.try_set(None);
            people.try_set(Some(found));
        }
        Err(failure) => {
            problem.try_set(Some(failure.message));
        }
    };
    spawn_local(async move { show(read().await) });
    // The server takes the whole list. So it is read again first, or somebody
    // else's change of the last minutes would be lost.
    let set = move |user: Id, keep_out: bool| {
        spawn_local(async move {
            let id = channel.get_value();
            let mut now = match read().await {
                Ok(now) => now,
                Err(failure) => return show(Err(failure)),
            };
            if keep_out {
                now.insert(user);
            } else {
                now.remove(&user);
            }
            let command = BlockUsers {
                channel: id,
                users: now.iter().cloned().collect(),
            };
            if act(shell, &command).await.is_some() {
                show(Ok(now));
                changed.try_run(());
            }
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
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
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
