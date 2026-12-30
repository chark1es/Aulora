//! Who can't come back, and the dialog that keeps someone out.
use crate::{
    asked::{Paged, Pick, button, row},
    workspace,
};
use aulora_api::{
    Id,
    access::{Ban, BanUser, Bans, Unban},
};
use aulora_client_settings::{
    terms::BANS,
    words::{self, DELETED_ACCOUNT},
};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{Dialog, TextField};
use leptos::prelude::*;

fn line(list: Paged<Ban>, ban: Ban) -> AnyView {
    let name = if ban.deleted {
        DELETED_ACCOUNT.to_owned()
    } else {
        workspace().name(&ban.user)
    };
    let mut detail = vec![format!("Since {}", moment(ban.at))];
    detail.push(ban.expires_at.map_or_else(
        || "for good".to_owned(),
        |at| format!("until {}", moment(at)),
    ));
    let by = ban.actor.as_ref();
    detail.extend(by.map(|by| format!("by {}", workspace().name(by))));
    detail.extend(ban.reason.map(|reason| format!("“{reason}”")));
    let user = ban.user;
    let lift = button("Lift the ban", name.clone(), move || {
        list.run(Unban { user: user.clone() });
    });
    row(name, detail.join(" · "), lift)
}

pub(crate) fn page(shell: Shell, place: Place) -> AnyView {
    let list = Paged::new(shell, |before| Bans { before }).follow("workspace", "member");
    // One that lifts a ban isn't about a member.
    let list = list.seen(place.visible);
    view! {
        <p>"Someone who is here is banned on their own page, under People."</p>
        {list.draw("Nobody is banned.", line)}
    }
    .into_any()
}

/// Asks for how long and why. `gone` runs once they are banned.
#[component]
pub(crate) fn BanDialog(open: RwSignal<bool>, user: Id, gone: Callback<()>) -> impl IntoView {
    let shell = workspace().shell();
    let user = StoredValue::new(user);
    let terms = Pick::new(Signal::derive(|| {
        let terms = BANS.iter().enumerate();
        let terms = terms.map(|(at, (words, _))| (at.to_string(), (*words).to_owned()));
        terms.collect()
    }));
    let reason = RwSignal::new(String::new());
    let ban = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let chosen = terms.now();
        let mut found = BANS.iter().enumerate();
        let found = found.find(|(at, _)| at.to_string() == chosen);
        // Never for good because of something that couldn't be read.
        let Some((_, (_, duration_ms))) = found else {
            return;
        };
        let reason = reason.get_untracked().trim().to_owned();
        let command = BanUser {
            user: user.get_value(),
            reason: (!reason.is_empty()).then_some(reason),
            duration_ms: *duration_ms,
        };
        run(shell, command, move |()| {
            open.try_set(false);
            gone.try_run(());
        });
    };
    view! {
        <Dialog open title="Ban this person?">
            <p>"They lose access at once, and no invite lets them back in meanwhile."</p>
            <p>{words::THEIRS_STOPS}</p>
            <form on:submit=ban>
                {terms.field("For how long")}
                <TextField
                    label="Reason"
                    value=reason
                    required=false
                    hint="It is in the list of bans and in the audit log."
                />
                <button class="button danger" type="submit">
                    "Ban"
                </button>
            </form>
        </Dialog>
    }
}
