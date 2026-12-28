//! Backups: the last ones, and asking for one now.
use aulora_api::{
    administration::{GetOverview, STREAM},
    operations::{Backup, BackupState, BackupTrigger, Backups, RequestBackup, SwitchNights},
};
use aulora_client_settings::{amount::size, words};
use aulora_web_identity::moment;
use aulora_web_shell::Shell;
use aulora_web_ui::Toggle;
use aulora_web_workspace::asked::{Asked, fact, list};
use leptos::prelude::*;

/// Whether one is being made now.
fn runs(one: &Backup) -> bool {
    matches!(one.state, BackupState::Requested | BackupState::Running)
}

fn draw(one: Backup) -> AnyView {
    let mut detail = vec![words::backup(one.state).to_owned()];
    detail.push(
        match one.trigger {
            BackupTrigger::Scheduled => "made at night",
            BackupTrigger::Manual => "someone asked for it",
            BackupTrigger::Update => "before an update",
        }
        .to_owned(),
    );
    detail.extend(one.bytes.map(size));
    detail.extend(one.name);
    if one.one_disk {
        detail.push("all copies are on the disk that also holds the data".into());
    }
    detail.extend(one.message);
    if let Some(at) = one.checked_at {
        let found = if one.check_passed == Some(true) {
            "a trial restore found everything"
        } else {
            "a trial restore failed"
        };
        detail.push(format!("{found}, {}", moment(at)));
    }
    let at = one.finished_at.unwrap_or(one.requested_at);
    fact(moment(at), detail.join(" · "))
}

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::watching(shell, Backups {}, |all| all.iter().any(runs));
    let found = found.follow(STREAM, &["overview"]);
    let about = Asked::new(shell, GetOverview {}).follow(STREAM, &["overview"]);
    let nightly = Memo::new(move |_| about.with(|about| about.backups.nightly));
    // Why nobody can switch them here.
    let fixed = Memo::new(move |_| about.with(|about| words::fixed_nights(&about.backups)));
    let switch = Callback::new(move |on: bool| about.run(SwitchNights { on }));
    // Drawn once, or the switch would lose the keyboard with every answer.
    let known = Memo::new(move |_| about.with(|_| ()).is_some());
    let nights = move || {
        if !known.get() {
            return None;
        }
        let warning = move || {
            (nightly.get() == Some(false)).then(|| {
                view! {
                    <p class="problem" role="status">
                        "No backup is made at night on this server."
                    </p>
                }
            })
        };
        Some(view! {
            <Toggle
                label="A backup every night"
                checked=Signal::derive(move || nightly.get() == Some(true))
                disabled=Signal::derive(move || fixed.get().flatten().is_some())
                on_change=switch
            />
            <p class="hint">{move || fixed.get().flatten()}</p>
            {warning}
        })
    };
    let busy = Memo::new(move |_| found.with(|all| all.iter().any(runs)) == Some(true));
    let ask = move |_| {
        found.then(RequestBackup {}, move |_| {
            shell.say("The backup runner makes one as soon as it can.");
        });
    };
    let shown = move || {
        let all = found.get()?;
        if all.is_empty() {
            return Some(view! { <p>"There is none yet."</p> }.into_any());
        }
        Some(list("The last ones", all.into_iter().map(draw).collect()))
    };
    view! {
        {found.state()}
        {about.state()}
        {nights}
        <button class="button" type="button" disabled=move || busy.get() on:click=ask>
            {move || if busy.get() { "One is being made" } else { "Make a backup now" }}
        </button>
        {shown}
    }
    .into_any()
}
