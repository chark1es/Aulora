//! The server, for its owners.

use aulora_api::{
    administration::{
        CheckNow, Count, Environment, GetDeadJobs, GetEnvironment, GetOverview, Level, Overview,
        Place, RetryJobs,
    },
    identity::{GetMailSettings, GetSignInSettings, Source},
    licensing::{GetLicense, GetUsage, LicenseState, RemoveKey},
    operations::{
        Backups, GetUpdates, RequestBackup, RequestUpdate, SwitchNights, UpdateAction, UpdatePhase,
        UpdateProvider,
    },
};
use aulora_settings::{
    Field, Page, Settings, Why,
    variables::{Which, matches, source},
    words::{self, size},
};
use aulora_ui_gpui::kit::Kind;
use std::rc::Rc;

use super::account::change;
use crate::{
    form::{Form, button},
    view::{Act, View},
    when::{ago, moment},
};

fn count(count: Count) -> String {
    if count.exact {
        count.value.to_string()
    } else {
        // Counted in the background, up to half an hour ago.
        format!("about {}", count.value)
    }
}

pub fn overview(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetOverview {}) else {
        return;
    };
    let now = view.server_time(form.cx);
    checks(form, &found, now);
    form.section("What is on it");
    let counts = &found.counts;
    form.row("members", "Members and bots", count(counts.members), vec![]);
    form.row("channels", "Channels", count(counts.channels), vec![]);
    if let Some(devices) = counts.devices {
        form.row("devices", "Devices", count(devices), vec![]);
    }
    if let Some(files) = counts.files {
        form.row("files", "Files", count(files), vec![]);
    }
    if let Some(used) = found.storage.used_bytes {
        let mut words = size(used.value);
        if found.storage.quota_bytes > 0 {
            words.push_str(&format!(" of {}", size(found.storage.quota_bytes)));
        }
        form.link("storage", "Storage", words, Page::Storage);
    }
    let largest = words::bytes(found.storage.largest_upload());
    form.row("largest", "Largest upload", largest, vec![]);

    form.section("Backups");
    let backups = &found.backups;
    let good = backups.last_good_at.map(|at| ago(at, now));
    let good = good.unwrap_or("There is none yet".into());
    form.link("backups", "Last good backup", good, Page::Backups);
    let checked = backups.last_checked_at.map(|at| ago(at, now));
    let checked = checked.unwrap_or("Nobody has tried it yet".into());
    form.row(
        "restore",
        "Last trial restore that found everything",
        checked,
        vec![],
    );

    jobs(view, form, &found);
    keys(form, &found);
    form.section("Versions");
    form.link("version", "Aulora", found.version.clone(), Page::Updates);
    form.row(
        "database",
        "Postgres",
        found.database_version.clone(),
        vec![],
    );
    form.row(
        "schema",
        "Newest migration",
        found.schema.to_string(),
        vec![],
    );
    let least = format!("{} or later", found.min_client_version);
    form.row("clients", "Apps that can connect", least, vec![]);
    let state = words::license(found.license.state);
    form.link("license", "License", state, Page::License);
}

fn checks(form: &mut Form, found: &Overview, now: i64) {
    form.section("How it is");
    let broken = found.checks.iter().any(|one| one.level == Level::Broken);
    if broken {
        form.status(
            "broken",
            "Something is broken. The worst comes first.",
            true,
        );
    }
    for check in &found.checks {
        let level = words::level(check.level);
        let words = format!("{}: {level}", check.what);
        form.row(
            &format!("check.{}", check.what),
            words,
            check.detail.clone(),
            vec![],
        );
    }
    let looked = match found.checked_at {
        Some(at) => format!("Mail, storage, calls and push were tried {}.", ago(at, now)),
        None => "Mail, storage, calls and push haven’t been tried yet.".into(),
    };
    form.muted(looked);
    form.button("check", "Try everything now", Kind::Other, |view, _, cx| {
        change(view, CheckNow {}, cx);
    });
}

fn jobs(view: &mut View, form: &mut Form, found: &Overview) {
    form.section("Background work");
    let jobs = &found.jobs;
    let most = |count: i64| {
        if count >= 10_000 {
            "10,000 or more".to_owned()
        } else {
            count.to_string()
        }
    };
    let words = format!(
        "{} waiting, {} running",
        most(jobs.queued),
        most(jobs.running)
    );
    form.row(
        "jobs",
        words,
        format!("{} gave up", most(jobs.dead)),
        vec![],
    );
    if jobs.dead == 0 {
        return;
    }
    for one in form.answer(view, &GetDeadJobs {}).unwrap_or_default() {
        let kind = one.kind.clone();
        let again = button(
            format!("retry.{kind}"),
            "Try again",
            Ok(()),
            move |view, _, cx| {
                change(view, RetryJobs { kind: kind.clone() }, cx);
            },
        );
        let error = one.error.clone().unwrap_or_default();
        let detail = format!("The last one {}. {error}", moment(one.newest_at));
        let words = format!("{} × {}", one.count, one.kind);
        form.row(&format!("dead.{}", one.kind), words, detail, vec![again]);
    }
}

fn keys(form: &mut Form, found: &Overview) {
    form.section("Encryption keys");
    for key in &found.keys {
        let health = words::key(key.health);
        let mut detail = vec![format!("From {}", key.provider), health.to_owned()];
        if !key.active {
            detail.push(match key.unused_since {
                Some(at) => format!(
                    "nothing needs it since {}, except for older backups",
                    moment(at)
                ),
                None => "still needed".into(),
            });
        }
        let places = key.used_by.iter().filter(|one| !one.ends);
        detail.extend(places.map(|one| format!("{} in {}", one.values, one.place)));
        let words = if key.active {
            format!("{}, in use", key.version)
        } else {
            key.version.clone()
        };
        form.row(
            &format!("key.{}", key.version),
            words,
            detail.join(" · "),
            vec![],
        );
    }
    if let Some(moves) = &found.resealing {
        let words = format!(
            "Everything gets the key {}: {} of {} places are done",
            moves.version, moves.finished, moves.places
        );
        let detail = format!("{} values moved, {} failed", moves.moved, moves.failed);
        form.row("resealing", words, detail, vec![]);
    }
}

pub fn storage(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetOverview {}) else {
        return;
    };
    let storage = found.storage;
    if let Some(used) = storage.used_bytes {
        form.row("used", "Used", size(used.value), vec![]);
    }
    if let Some(deleted) = storage.deleted_bytes {
        let detail = "They stay for some days. While this is more than the limit, nobody can \
                      upload.";
        let words = format!("Deleted, and still stored: {}", size(deleted.value));
        form.row("deleted", words, detail, vec![]);
    }
    form.section("Limits");
    form.line(
        view,
        Field::Quota,
        "All files together, such as 50 GiB. 0 is no limit",
        Ok(()),
    );
    form.line(
        view,
        Field::LargestUpload,
        "Largest upload, at most 16 GiB",
        Ok(()),
    );
    form.muted("These win over what the deployment says.");
    form.save(view);
}

/// A variable that is secret: whether it is set, and a field for another value.
fn secret(view: &mut View, form: &mut Form, key: &str, page: Page, locked: bool) {
    if locked {
        return;
    }
    let (own, name) = (key.to_owned(), format!("secret.{key}"));
    let field = name.clone();
    let set: Act = Rc::new(move |view, w, cx| {
        let value = view.take_secret(&field, w, cx);
        view.drive(cx, |settings, accounts, now| {
            settings.set_secret(accounts, &page, &own, &value, now)
        });
        view.unpick("secret", cx);
    });
    if view.picked("secret") == Some(key) {
        form.secret(view, &name, "New value", Some(set.clone()));
        form.main(&format!("{name}.set"), "Set it", true, set);
    } else {
        let own = key.to_owned();
        let id = format!("{name}.open");
        form.button(
            &id,
            format!("Set {key}"),
            Kind::Quiet,
            move |view, _, cx| {
                view.pick("secret", own.clone(), cx);
            },
        );
    }
}

fn clear(key: &str, page: Page, set: bool, locked: bool) -> Vec<crate::form::Button> {
    if !set {
        return vec![];
    }
    let may = if locked { Err(Why::Locked) } else { Ok(()) };
    let own = key.to_owned();
    vec![button(
        format!("clear.{key}"),
        "Reset",
        may,
        move |view, _, cx| {
            view.drive(cx, |settings, accounts, now| {
                settings.clear_variable(accounts, &page, &own, now)
            });
        },
    )]
}

pub fn variables(view: &mut View, form: &mut Form) {
    let Some(Environment {
        locked,
        mut variables,
    }) = form.answer(view, &GetEnvironment {})
    else {
        return;
    };
    if locked {
        form.why(Err(Why::Locked));
    } else {
        form.text("What is set here wins over the deployment, at once and on every server.");
    }
    form.own(view, "find", "Find a setting", None);
    let mut all = Which::ALL.into_iter();
    let which = all.find(|one| view.picked("which") == Some(one.words()));
    let which = which.unwrap_or_default();
    form.choice(
        "which",
        "Which ones",
        &Which::ALL.map(|one| (one.words(), one.words())),
        which.words(),
        Ok(()),
        |view, value, cx| {
            view.pick("which", value.to_owned(), cx);
        },
    );
    let text = view.value("find", form.cx);
    variables.retain(|one| {
        // Something that isn't saved never hides.
        let written = form.written(view, &Field::Variable(one.key.clone()));
        written.is_some_and(|written| written.changed) || matches(one, which, &text)
    });
    if variables.is_empty() {
        form.status("none", "No setting is like that.", false);
    }
    let mut group = String::new();
    for one in variables {
        if one.group != group {
            group.clone_from(&one.group);
            form.muted(group.clone());
        }
        let default = if one.default.is_empty() {
            String::new()
        } else {
            format!(" Without it: {}.", one.default)
        };
        let elsewhere = match one.place {
            Place::Here => "",
            Place::SignIn => " Change it under “Ways to sign in”.",
            Place::Mail => " Change it under “Mail”.",
            Place::Storage => " Change it under “Storage”.",
            Place::Deployment => " Only whoever runs the server can change it.",
        };
        let detail = format!("{}. {}{default}{elsewhere}", source(one.source), one.help);
        let here = one.place == Place::Here;
        let set = here && one.source == Source::Owner;
        let buttons = clear(&one.key, Page::Variables, set, locked);
        form.row(
            &format!("variable.{}", one.key),
            one.key.clone(),
            detail,
            buttons,
        );
        if !here {
            continue;
        }
        if one.secret {
            secret(view, form, &one.key, Page::Variables, locked);
        } else if !locked {
            let label = format!("Value of {}", one.key);
            form.named(view, Field::Variable(one.key.clone()), label, Ok(()));
        }
    }
    form.save(view);
}

pub fn sign_in(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetSignInSettings {}) else {
        return;
    };
    form.section("Ways in");
    for switch in &found.switches {
        let method = switch.method.clone();
        let name = if method == "local" {
            "Email and password".to_owned()
        } else {
            method.clone()
        };
        let key = format!("method.{method}");
        form.switch(
            &key,
            name,
            "",
            switch.enabled,
            Ok(()),
            move |view, on, cx| {
                view.drive(cx, |settings, accounts, now| {
                    settings.switch_method(accounts, &method, on, now)
                });
            },
        );
        if switch.method != "local" && switch.enabled {
            let provider = switch.method.clone();
            let id = format!("probe.{provider}");
            let words = format!("See whether {provider} answers");
            form.button(&id, words, Kind::Quiet, move |view, _, cx| {
                view.drive(cx, |settings, accounts, now| {
                    settings.probe(accounts, &provider, now)
                });
            });
        }
    }
    form.section("Addresses to register at each provider");
    for one in &found.callbacks {
        // The address is in the field that has a name elsewhere.
        form.copyable(&format!("callback.{}", one.id), &one.id, &one.name);
    }
    form.section("Settings");
    if found.locked {
        form.why(Err(Why::Locked));
    }
    for one in &found.settings {
        let set = one.source == Source::Owner;
        let buttons = clear(&one.key, Page::SignIn, set, found.locked);
        let row = format!("setting.{}", one.key);
        form.row(&row, one.key.clone(), source(one.source), buttons);
        if one.secret {
            secret(view, form, &one.key, Page::SignIn, found.locked);
        } else if !found.locked {
            let label = format!("Value of {}", one.key);
            form.named(view, Field::Variable(one.key.clone()), label, Ok(()));
        }
    }
    form.save(view);
}

const RELAYS: [(&str, &str); 2] = [("smtp", "A mail relay (SMTP)"), ("resend", "Resend")];
const TLS: [(&str, &str); 3] = [
    ("starttls", "STARTTLS, mostly port 587"),
    ("implicit", "TLS from the start, mostly port 465"),
    ("none", "None, only inside a private network"),
];

/// What Enter and the button do on that page.
pub fn save_mail(view: &mut View, w: &mut gpui::Window, cx: &mut gpui::Context<View>) {
    let password = view.take_typed("password", w, cx);
    let key = view.take_typed("resend", w, cx);
    view.drive(cx, |settings, accounts, now| {
        settings.save_mail(accounts, password.as_ref(), key.as_ref(), now)
    });
}

pub fn mail(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetMailSettings {}) else {
        return;
    };
    form.text(match found.source {
        Source::Unset => "This server can’t send mail yet. People can’t join without it.",
        Source::Environment => "The deployment says how. What you save here wins over it.",
        Source::Owner => "An owner has set this here.",
    });
    let text = |form: &Form, view: &View, field: &Field| {
        let written = form.written(view, field);
        written.map(|written| written.text).unwrap_or_default()
    };
    let relay = text(form, view, &Field::Provider);
    form.choice(
        "relay",
        "How mail is sent",
        &RELAYS,
        &relay,
        Ok(()),
        |view, value, cx| {
            view.write(Field::Provider, value.to_owned(), cx);
        },
    );
    form.line(
        view,
        Field::Sender,
        "From, such as Aulora <aulora@example.com>",
        Ok(()),
    );
    let save: Act = Rc::new(View::save);
    if relay == "smtp" {
        form.line(view, Field::Host, "Host", Ok(()));
        form.line(view, Field::Port, "Port", Ok(()));
        let tls = text(form, view, &Field::Tls);
        form.choice(
            "tls",
            "Encryption",
            &TLS,
            &tls,
            Ok(()),
            |view, value, cx| {
                view.write(Field::Tls, value.to_owned(), cx);
            },
        );
        form.line(view, Field::Username, "Username", Ok(()));
        form.secret(view, "password", "Password", Some(save.clone()));
        form.muted(if found.has_password {
            "One is saved. Leave this empty to keep it."
        } else {
            "None is saved."
        });
    } else if relay == "resend" {
        form.secret(view, "resend", "API key", Some(save.clone()));
        form.muted(if found.has_resend_key {
            "One is saved. Leave this empty to keep it."
        } else {
            "None is saved."
        });
    }
    form.main("mail.save", "Save", true, save);
    form.section("Try it");
    form.muted(match found.tested_at {
        Some(at) => format!("The last test was accepted {}.", moment(at)),
        None => "No test mail was accepted with these settings yet.".into(),
    });
    let test: Act = Rc::new(|view, w, cx| {
        let to = view.take("to", w, cx);
        view.drive(cx, |settings, accounts, now| {
            settings.test_mail(accounts, &to, now)
        });
    });
    form.own(
        view,
        "to",
        "Address that gets a test mail",
        Some(test.clone()),
    );
    form.main("mail.test", "Send the test mail", true, test);
}

pub fn backups(view: &mut View, form: &mut Form) {
    if let Some(Overview { backups, .. }) = form.answer(view, &GetOverview {}) {
        if !backups.nightly {
            let words = "No backup is made at night on this server.";
            form.status("nightly", words, true);
        }
        let reason = words::fixed_nights(&backups).map(str::to_owned);
        form.switch_unless(
            "nights",
            "A backup every night",
            "You can ask for one at any time, whether this is on or off.",
            backups.nightly,
            reason,
            |view, on, cx| {
                change(view, SwitchNights { on }, cx);
            },
        );
    }
    form.button("backup", "Make a backup now", Kind::Other, |view, _, cx| {
        change(view, RequestBackup {}, cx);
    });
    form.section("Backups");
    let Some(all) = form.answer(view, &Backups {}) else {
        return;
    };
    if all.is_empty() {
        form.muted("There is none yet.");
    }
    for one in &all {
        let mut detail = vec![words::backup(one.state).to_owned()];
        detail.extend(one.bytes.map(size));
        detail.extend(one.name.clone());
        if one.one_disk {
            detail.push("all copies are on the disk that also holds the data".into());
        }
        detail.extend(one.message.clone());
        if let Some(at) = one.checked_at {
            detail.push(match one.check_passed {
                Some(true) => format!("a trial restore found everything, {}", moment(at)),
                _ => format!("a trial restore failed, {}", moment(at)),
            });
        }
        let at = one.finished_at.unwrap_or(one.requested_at);
        form.row(one.id.as_str(), moment(at), detail.join(" · "), vec![]);
    }
}

pub fn updates(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetUpdates {}) else {
        return;
    };
    let current = format!("Version {}", found.current_version);
    form.row("current", current, words::newest_version(&found), vec![]);
    let phase = words::update(found.phase);
    form.status("phase", found.step.clone().unwrap_or(phase.into()), false);
    if let Some(error) = &found.error {
        form.status("error", error.clone(), true);
    }
    if let Some(held) = &found.held {
        form.status("held", held.clone(), true);
    }
    if !found.connected {
        let words = "Nothing on this server carries out updates. Whoever runs it has to do that.";
        form.status("connected", words, true);
    }
    if let Some(at) = found.checked_at {
        form.muted(format!("Last looked {}", moment(at)));
    }
    if let Some(how) = words::how_updates_come(&found) {
        form.muted(how);
    }
    let rests = matches!(found.phase, UpdatePhase::Idle | UpdatePhase::Ready);
    if found.connected && found.held.is_none() && rests {
        let ask = |action| {
            move |view: &mut View, _: &mut gpui::Window, cx: &mut gpui::Context<View>| {
                change(view, RequestUpdate::of(action), cx);
            }
        };
        let mut buttons = vec![button(
            "look",
            "Look for a new version",
            Ok(()),
            ask(UpdateAction::Check),
        )];
        // Coolify downloads and installs in one step.
        if found.provider == UpdateProvider::Host {
            buttons.push(button(
                "download",
                "Download it",
                Ok(()),
                ask(UpdateAction::Download),
            ));
        }
        if found.phase == UpdatePhase::Ready {
            // The one on the screen. Another can be offered before somebody says yes.
            let version = found.latest_version.clone();
            buttons.push(button(
                "install",
                "Install…",
                Ok(()),
                move |view, w, cx| {
                    let name = version.as_deref().unwrap_or("the new version");
                    let question = format!("Install {name}?");
                    let version = version.clone();
                    let install: Act = Rc::new(move |view, _, cx| {
                        change(view, RequestUpdate::install(version.clone()), cx);
                    });
                    view.ask(
                        &question,
                        "The server makes a backup first. Nobody can use it until it has started \
                     again.",
                        "Install",
                        install,
                        w,
                        cx,
                    );
                },
            ));
        }
        form.buttons(buttons);
    }
    if let Some(notes) = &found.notes {
        form.section("What is new");
        form.text(notes.clone());
    }
}

pub fn license(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetLicense {}) else {
        return;
    };
    let state = words::license(found.state);
    form.row("state", state, found.note.clone(), vec![]);
    if let Some(licensee) = &found.licensee {
        form.row("licensee", "Licensed to", licensee.clone(), vec![]);
    }
    if let Some(tier) = &found.tier {
        form.row("tier", "Kind", tier.clone(), vec![]);
    }
    if let Some(at) = found.expires_at {
        form.row("expires", "Until", moment(at), vec![]);
    }
    if let Some(problem) = &found.problem {
        form.status("license.problem", problem.clone(), true);
    }
    if let Some(at) = found.checked_at {
        form.muted(format!(
            "The licensing server last answered {}.",
            moment(at)
        ));
    }
    form.muted("A license never decides what anyone can read or do.");

    form.section("Key");
    if let Some(key) = &found.masked_key {
        let remove = button("license.remove", "Remove", Ok(()), |view, w, cx| {
            view.ask(
                "Remove the license key?",
                "Everything goes on working. Reports that wait are still delivered.",
                "Remove",
                Rc::new(|view, _, cx| change(view, RemoveKey {}, cx)),
                w,
                cx,
            );
        });
        form.row("license.key", key.clone(), "", vec![remove]);
    }
    if found.state != LicenseState::Unlicensed {
        form.button(
            "license.check",
            "Ask the licensing server now",
            Kind::Other,
            |view, _, cx| {
                view.drive(cx, Settings::check_license);
            },
        );
    }
    let set: Act = Rc::new(|view, w, cx| {
        let key = view.take_secret("license", w, cx);
        view.drive(cx, |settings, accounts, now| {
            settings.set_license(accounts, &key, now)
        });
    });
    form.secret(view, "license", "License key", Some(set.clone()));
    form.main("license.set", "Use this key", true, set);

    form.section("People each month");
    form.muted("Only the number is reported, and nobody’s name.");
    for month in form.answer(view, &GetUsage {}).unwrap_or_default() {
        let detail = match (month.final_reported, month.reported_at) {
            (true, _) => "Reported for good".to_owned(),
            (false, Some(at)) => format!("Last reported {}", moment(at)),
            (false, None) => "Not reported yet".to_owned(),
        };
        let words = format!("{}: {} people", month.month, month.active_users);
        form.row(
            &format!("month.{}.{}", month.license_id, month.month),
            words,
            detail,
            vec![],
        );
    }
}
