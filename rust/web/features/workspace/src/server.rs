//! The server as its owners see it: whether everything works, and what is on it.
//! There is nothing to set here.
use aulora_api::{
    Code,
    administration::{
        CheckNow, Count, DeadJobs, GetDeadJobs, GetOverview, KeyHealth, Level, Overview, RetryJobs,
        STREAM,
    },
    licensing::LicenseState,
};
use aulora_web_client::{Link, StreamUpdate};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{For, Show};
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// Where each number of [`aulora_api::administration::Jobs`] stops.
const MOST_JOBS: i64 = 10_000;
/// How long a server that couldn't answer is left alone.
const AGAIN: Duration = Duration::from_secs(5);

fn count(count: Count) -> String {
    if count.exact {
        count.value.to_string()
    } else {
        // Counted in the background, up to half an hour ago.
        format!("about {}", count.value)
    }
}

/// Without numbers that have a point: those bring 13 kB of tables.
fn size(bytes: i64) -> String {
    const UNITS: [(&str, i64); 4] = [
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    let unit = UNITS.iter().find(|(_, unit)| bytes >= *unit);
    let Some((name, unit)) = unit else {
        return format!("{bytes} bytes");
    };
    let (whole, tenth) = (bytes / unit, bytes % unit * 10 / unit);
    if whole < 10 && tenth > 0 {
        format!("{whole}.{tenth} {name}")
    } else {
        format!("{whole} {name}")
    }
}

fn jobs(count: i64) -> String {
    if count >= MOST_JOBS {
        format!("{MOST_JOBS} or more")
    } else {
        count.to_string()
    }
}

fn level(level: Level) -> &'static str {
    match level {
        Level::Ok => "works",
        Level::Warning => "needs attention",
        Level::Broken => "is broken",
        Level::Off => "isn't set up",
    }
}

/// One line of a list, and what there is to say about it.
fn fact(name: impl Into<String>, detail: impl Into<String>) -> AnyView {
    let (name, detail) = (name.into(), detail.into());
    view! {
        <li>
            <p>{name}</p>
            <p class="hint">{detail}</p>
        </li>
    }
    .into_any()
}

fn facts(title: &'static str, all: Vec<AnyView>) -> AnyView {
    view! {
        <section aria-label=title>
            <h2>{title}</h2>
            <ul role="list" class="rows">
                {all}
            </ul>
        </section>
    }
    .into_any()
}

fn draw(found: Overview) -> AnyView {
    let checks = found.checks.into_iter().map(|check| {
        fact(
            format!("{} {}", check.what, level(check.level)),
            check.detail,
        )
    });
    let looked = found.checked_at.map_or_else(
        || "Mail, storage, calls and push haven't been tried yet.".to_owned(),
        |at| {
            format!(
                "Mail, storage, calls and push were last tried {}.",
                moment(at)
            )
        },
    );

    let (counts, storage) = (found.counts, found.storage);
    let mut on_it = vec![
        fact("Members and bots", count(counts.members)),
        fact("Channels", count(counts.channels)),
    ];
    on_it.extend(
        counts
            .devices
            .map(|devices| fact("Devices", count(devices))),
    );
    on_it.extend(counts.files.map(|files| fact("Files", count(files))));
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
        "None is made at night. Whoever runs this server has switched that off."
    };
    let backups = vec![
        fact("Nightly backups", nightly),
        fact(
            "Last good backup",
            at(backups.last_good_at, "There is none yet."),
        ),
        fact(
            "Last trial restore that found everything",
            at(backups.last_checked_at, "Nobody has tried it yet."),
        ),
    ];

    let keys = found.keys.into_iter().map(|key| {
        let health = match key.health {
            KeyHealth::Ready => "Works",
            KeyHealth::Unproven => "Nothing has shown yet that it is the right one",
            KeyHealth::Blocked => "Can't be used",
        };
        let name = if key.active {
            format!("{}, in use", key.version)
        } else {
            key.version
        };
        fact(name, format!("{health}. From {}.", key.provider))
    });
    let license = match found.license.state {
        LicenseState::Unlicensed => "No license key",
        LicenseState::Active => "Active",
        LicenseState::Expired => "Expired",
        LicenseState::Invalid => "Not valid",
    };
    let versions = vec![
        fact("Aulora", found.version),
        fact(
            "Apps that can connect",
            format!("{} or later", found.min_client_version),
        ),
        fact("Postgres", found.database_version),
        fact("Newest migration", found.schema.to_string()),
        fact(format!("License: {license}"), found.license.note),
    ];
    let work = found.jobs;
    let work = vec![fact(
        format!(
            "{} waiting, {} running",
            jobs(work.queued),
            jobs(work.running)
        ),
        format!("{} gave up", jobs(work.dead)),
    )];
    view! {
        {facts("How it is", checks.collect())}
        <p class="hint">{looked}</p>
        {facts("What is on it", on_it)}
        {facts("Backups", backups)}
        {facts("Encryption keys", keys.collect())}
        {facts("Versions", versions)}
        {facts("Background work", work)}
    }
    .into_any()
}

#[component]
pub(crate) fn ServerPage(shell: Shell) -> impl IntoView {
    // With the time of the answer, here and not at the server.
    let found = RwSignal::new(None::<(Overview, i64)>);
    let dead = RwSignal::new(Vec::<DeadJobs>::new());
    let problem = RwSignal::new(None::<String>);
    // One question at a time. What happens meanwhile is asked for once more.
    let (asking, again) = (StoredValue::new(false), StoredValue::new(false));
    let load = move || {
        // A stream can say something once more after its view is gone.
        let Some(busy) = asking.try_get_value() else {
            return;
        };
        if busy {
            again.try_set_value(true);
            return;
        }
        asking.try_set_value(true);
        spawn_local(async move {
            let http = shell.http();
            loop {
                let answer = http.ask(&GetOverview {}).await;
                let failed = match &answer {
                    Ok(overview) if overview.jobs.dead > 0 => http.ask(&GetDeadJobs {}).await,
                    _ => Ok(vec![]),
                };
                // Nobody looks at it any more, or this person is no owner now.
                if asking.try_get_value().is_none() {
                    return;
                }
                match (answer, failed) {
                    (Ok(overview), Ok(failed)) => {
                        found.try_set(Some((overview, js_sys::Date::now() as i64)));
                        dead.try_set(failed);
                        problem.try_set(None);
                    }
                    (Err(failure), _) | (_, Err(failure)) => {
                        let busy = matches!(failure.code, Code::Unavailable | Code::RateLimited);
                        problem.try_set(Some(failure.message));
                        if busy {
                            pause(AGAIN).await;
                            again.try_set_value(true);
                        }
                    }
                }
                if !again.try_get_value().unwrap_or(false) {
                    asking.try_set_value(false);
                    return;
                }
                again.try_set_value(false);
            }
        });
    };
    let link = shell.link();
    let online = Memo::new(move |_| link.get() == Link::Online);
    Effect::new(move |_| {
        if online.get() {
            load();
        }
    });
    // Its events have no content, and say only that something is different.
    let follows = shell.live().subscribe(STREAM, move |update| match update {
        StreamUpdate::Snapshot { .. } | StreamUpdate::Event { .. } => load(),
        StreamUpdate::Closed(_) => {
            found.try_set(None);
            dead.try_set(vec![]);
        }
        StreamUpdate::Ready | StreamUpdate::Signal { .. } | StreamUpdate::Delayed => {}
    });
    let follows = StoredValue::new_local(Some(follows));
    on_cleanup(move || {
        follows.try_set_value(None);
    });

    // An answer that says the same leaves the page as it is.
    let shown = Memo::new(move |_| {
        found.with(|found| found.as_ref().map(|(overview, _)| overview.clone()))
    });
    let state = move || {
        let from = found.with(|found| found.as_ref().map(|(_, at)| *at));
        match (online.get(), from) {
            (true, Some(_)) => None,
            // It says itself why there is nothing.
            (true, None) if problem.with(Option::is_some) => None,
            (true, None) => Some("Loading…".to_owned()),
            (false, Some(at)) => Some(format!("You're offline. This is from {}.", moment(at))),
            (false, None) => Some("You're offline. This shows once you're connected.".to_owned()),
        }
    };
    let check = move |_| {
        run(shell, CheckNow {}, move |()| {
            shell.say("Everything is being tried. The page changes by itself.");
        });
    };
    let retry = move |one: DeadJobs| {
        let label = format!("Try again: {}", one.kind);
        let last = one.error.unwrap_or_default();
        let detail = format!("The last one {}. {last}", moment(one.newest_at));
        let (kind, name) = (one.kind.clone(), format!("{} × {}", one.count, one.kind));
        view! {
            <li class="row">
                <div>
                    <p>{name}</p>
                    <p class="hint">{detail}</p>
                </div>
                <button
                    class="button"
                    type="button"
                    aria-label=label
                    on:click=move |_| {
                        run(shell, RetryJobs { kind: kind.clone() }, move |_| load());
                    }
                >
                    "Try again"
                </button>
            </li>
        }
    };
    view! {
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <p class="hint" role="status">
            {state}
        </p>
        <button class="button" type="button" on:click=check>
            "Try everything now"
        </button>
        {move || shown.get().map(draw)}
        <Show when=move || dead.with(|dead| !dead.is_empty())>
            <section aria-label="Work that gave up">
                <h2>"Work that gave up"</h2>
                <ul role="list" class="rows">
                    <For
                        each=move || dead.get()
                        key=|one| (one.kind.clone(), one.count, one.newest_at)
                        children=retry
                    />
                </ul>
            </section>
        </Show>
    }
}
