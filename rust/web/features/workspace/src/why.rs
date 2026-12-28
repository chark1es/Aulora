//! What someone may do, and which role or exception decides it.
use crate::{asked::Asked, asked::Pick, workspace};
use aulora_api::{
    Id,
    access::{Explain, Explanation, Scope},
};
use aulora_client_settings::words::{RIGHTS, because};
use aulora_web_identity::moment;
use aulora_web_ui::Dialog;
use leptos::prelude::*;

fn draw(found: &Explanation) -> AnyView {
    let role = |id: &Id| {
        let roles = workspace().roles();
        let name = roles.with(|roles| Some(roles.iter().find(|one| one.id == *id)?.name.clone()));
        name.unwrap_or_else(|| "a role that is gone".into())
    };
    let person = |id: &Id| workspace().name(id);
    let mut first = vec![];
    if found.banned {
        first.push("They are banned, so none of this counts now.".to_owned());
    }
    if let Some(until) = found.timeout_until {
        let until = moment(until);
        first.push(format!(
            "They are in a timeout until {until}, and can only read."
        ));
    }
    if !found.visible {
        first.push("They can't see this channel, so nothing in it is possible.".to_owned());
    }
    let groups = RIGHTS.iter().map(|(title, rights)| {
        let rows = rights.iter().filter_map(|(right, words)| {
            let decision = found
                .decisions
                .iter()
                .find(|one| one.permission == *right)?;
            let answer = if decision.allowed { "Yes" } else { "No" };
            let why = because(decision, role, person);
            Some(view! {
                <li>
                    <p>{format!("{words}: {answer}")}</p>
                    <p class="hint">{why}</p>
                </li>
            })
        });
        view! {
            <section aria-label=*title>
                <h3>{*title}</h3>
                <ul role="list" class="rows">
                    {rows.collect_view()}
                </ul>
            </section>
        }
        .into_any()
    });
    let groups: Vec<AnyView> = groups.collect();
    let first = first.into_iter().map(|line| view! { <p>{line}</p> });
    view! {
        {first.collect_view()}
        {groups}
    }
    .into_any()
}

/// For whoever manages roles.
#[component]
pub(crate) fn Why(open: RwSignal<bool>, user: Id) -> impl IntoView {
    let shell = workspace().shell();
    let user = StoredValue::new(user);
    let places = Memo::new(|_| {
        let mut places = vec![(String::new(), "In the whole workspace".to_owned())];
        for (_, channels) in workspace().arranged() {
            let channels = channels.iter();
            places.extend(channels.map(|one| (one.id.to_string(), workspace().title(one))));
        }
        places
    });
    let place = Pick::new(places.into());
    let chosen = Memo::new(move |_| place.get());
    // Each place is a question of its own.
    let answer = move || {
        let scope = Id::new(chosen.get()).map_or(Scope::Workspace, Scope::Channel);
        let question = Explain {
            user: Some(user.get_value()),
            scope,
        };
        let found = Asked::new(shell, question).follow("workspace", &["access", "roles", "member"]);
        view! {
            {found.state()}
            {move || found.with(draw)}
        }
    };
    view! {
        <Dialog open title="What they may do, and why">
            {place.field("Where")}
            {answer}
        </Dialog>
    }
}
