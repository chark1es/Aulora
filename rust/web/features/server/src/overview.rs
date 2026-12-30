//! Whether everything works, and what is on the server.
use aulora_api::administration::{
    CheckNow, Count, DeadJobs, GetDeadJobs, GetOverview, Overview, RetryJobs, STREAM,
};
use aulora_client_settings::{amount::size, words};
use aulora_web_identity::moment;
use aulora_web_shell::Shell;
use aulora_web_workspace::asked::{Asked, button, fact, list, row};
use leptos::prelude::*;

/// Where each number of [`aulora_api::administration::Jobs`] stops.
const MOST_JOBS: i64 = 10_000;

fn count(count: Count) -> String {
    if count.exact {
        count.value.to_string()
    } else {
        // Counted in the background, up to half an hour ago.
        format!("about {}", count.value)
    }
}

fn jobs(count: i64) -> String {
    if count >= MOST_JOBS {
        format!("{MOST_JOBS} or more")
    } else {
        count.to_string()
    }
}

fn draw(found: Overview) -> AnyView {
    let checks = found.checks.into_iter().map(|check| {
        let level = words::level(check.level);
        fact(format!("{}: {level}", check.what), check.detail)
    });
    let looked = found.checked_at.map_or_else(
        || "Mail, storage, calls and push haven't been tried yet.".to_owned(),
        |at| {
            let at = moment(at);
            format!("Mail, storage, calls and push were last tried {at}.")
        },
    );

    let (counts, storage) = (found.counts, found.storage);
    let mut on_it = vec![
        fact("Members and bots", count(counts.members)),
        fact("Channels", count(counts.channels)),
    ];
    on_it.extend(counts.devices.map(|all| fact("Devices", count(all))));
    on_it.extend(counts.files.map(|all| fact("Files", count(all))));
    if let Some(used) = storage.used_bytes {
        let limit = match storage.quota_bytes {
            0 => "without a limit".to_owned(),
            quota => format!("of {}", size(quota)),
        };
        on_it.push(fact("Storage", format!("{} {limit}", size(used.value))));
    }
    on_it.push(fact("Largest upload", size(storage.largest_upload())));

    let at = |at: Option<i64>, never: &str| at.map_or_else(|| never.to_owned(), moment);
    let backups = found.backups;
    let nightly = if backups.nightly {
        "One is made every night."
    } else {
        words::fixed_nights(&backups)
            .unwrap_or("None is made at night. An owner has turned that off.")
    };
    let good = at(backups.last_good_at, "There is none yet.");
    let checked = at(backups.last_checked_at, "Nobody has tried it yet.");
    let backups = vec![
        fact("Nightly backups", nightly),
        fact("Last good backup", good),
        fact("Last trial restore that found everything", checked),
    ];

    let keys = found.keys.into_iter().map(|key| {
        let health = words::key(key.health);
        let name = if key.active {
            format!("{}, in use", key.version)
        } else {
            key.version
        };
        fact(name, format!("{health}. From {}.", key.provider))
    });
    let license = words::license(found.license.state);
    let clients = format!("{} or later", found.min_client_version);
    let versions = vec![
        fact("Aulora", found.version),
        fact("Apps that can connect", clients),
        fact("Postgres", found.database_version),
        fact("Newest migration", found.schema.to_string()),
        fact(format!("License: {license}"), found.license.note),
    ];
    let work = found.jobs;
    let (queued, running) = (jobs(work.queued), jobs(work.running));
    let work = vec![fact(
        format!("{queued} waiting, {running} running"),
        format!("{} gave up", jobs(work.dead)),
    )];
    view! {
        {list("How it is", checks.collect())}
        <p class="hint">{looked}</p>
        {list("What is on it", on_it)}
        {list("Backups", backups)}
        {list("Encryption keys", keys.collect())}
        {list("Versions", versions)}
        {list("Background work", work)}
    }
    .into_any()
}

pub fn page(shell: Shell) -> AnyView {
    let found = Asked::new(shell, GetOverview {}).follow(STREAM, &[]);
    let dead = Asked::new(shell, GetDeadJobs {}).follow(STREAM, &["overview"]);
    let check = move |_| {
        found.then(CheckNow {}, move |()| {
            shell.say("Everything is being tried. The page changes by itself.");
        });
    };
    let failed = move |one: DeadJobs| {
        let last = one.error.unwrap_or_default();
        let detail = format!("The last one {}. {last}", moment(one.newest_at));
        let name = format!("{} × {}", one.count, one.kind);
        let kind = one.kind.clone();
        let again = button("Try again", one.kind, move || {
            dead.run(RetryJobs { kind: kind.clone() });
        });
        row(name, detail, again)
    };
    view! {
        {found.state()}
        <button class="button" type="button" on:click=check>
            "Try everything now"
        </button>
        {move || found.get().map(draw)}
        {dead.trouble()}
        {move || {
            let all = dead.get().filter(|dead| !dead.is_empty())?;
            Some(list("Work that gave up", all.into_iter().map(failed).collect()))
        }}
    }
    .into_any()
}
