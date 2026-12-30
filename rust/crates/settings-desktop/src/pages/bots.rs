//! Webhooks, bots, and the tokens with which AI clients work on bots.

use aulora_api::{
    Id,
    access::Permissions,
    bots::{
        Bot, Bots, DeleteBot, GetGrants, GetRunner, GetSource, Language, Logs, Lost, MCP_DAYS,
        McpScope, McpTokens, Output, RestartBot, Revisions, RevokeMcpToken, RevokeToken, Runner,
        SaveFiles, SetEnv, Setting, SwitchBot, Template, Undeploy,
    },
    webhooks::{DeleteWebhook, UpdateWebhook, Webhooks},
};
use aulora_settings::{EVERYWHERE, Field, May, NewBot, Page, bot::is_path, parse_rights, words};
use aulora_ui_gpui::kit::Kind;
use std::rc::Rc;

use super::{
    about,
    account::{change, revealed},
    approve::look,
    called, may,
    people::rights,
};
use crate::{
    form::{Form, button},
    view::{Act, View},
    when::moment,
};

/// The channels where this person may manage webhooks, by name.
fn places(view: &View, form: &Form) -> Vec<(Id, String)> {
    let found = about(view, form.cx, |account, rights| {
        let all = account.lists.channels();
        let own = all.filter(|one| rights.webhooks(one).is_ok());
        let own = own.map(|one| (one.id.clone(), account.lists.title(one)));
        own.collect::<Vec<_>>()
    });
    found.unwrap_or_default()
}

pub fn webhooks(view: &mut View, form: &mut Form) {
    revealed(view, form);
    let places = places(view, form);
    let options: Vec<(&str, &str)> = places
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    form.text("A webhook is an address. Whatever another program sends there is posted here.");
    if !places.is_empty() {
        form.section("New webhook");
        let make: Act = Rc::new(|view, w, cx| {
            let Some(channel) = view.picked("channel").and_then(Id::new) else {
                return view.say("Choose a channel first.", cx);
            };
            let name = view.take("webhook", w, cx);
            view.drive(cx, |settings, accounts, now| {
                settings.create_webhook(accounts, channel, &name, now)
            });
        });
        form.own(view, "webhook", "Name", Some(make.clone()));
        let channel = view.picked("channel").unwrap_or_default().to_owned();
        form.choice(
            "channel",
            "Channel",
            &options,
            &channel,
            Ok(()),
            |view, value, cx| {
                view.pick("channel", value.to_owned(), cx);
            },
        );
        form.main("webhook.make", "Make the webhook", true, make);
    }
    form.section("Webhooks");
    let question = Webhooks { before: None };
    let Some(all) = form.list(view, &question) else {
        return;
    };
    if all.is_empty() {
        form.muted("None yet.");
    }
    for one in &all {
        let place = places.iter().find(|(id, _)| *id == one.channel);
        let place = place.map_or("a channel", |(_, name)| name.as_str());
        let by = called(view, &one.created_by, form.cx);
        let used = one.last_used_at.map(moment);
        let used = used.map_or("never used".to_owned(), |at| format!("last used {at}"));
        let mut detail = format!("Posts in {place} · made by {by} · {used}");
        if one.lost {
            detail = format!("{}. {detail}", words::WEBHOOK_LOST);
        }
        let (renewed, changed, asked) = (one.id.clone(), one.id.clone(), one.name.clone());
        let has = one.name.clone();
        let deleted = one.id.clone();
        let buttons = vec![
            button(
                format!("renew.{renewed}"),
                "New address",
                Ok(()),
                move |view, _, cx| {
                    let webhook = renewed.clone();
                    view.drive(cx, |settings, accounts, now| {
                        settings.renew_webhook(accounts, webhook, now)
                    });
                },
            ),
            button(
                format!("edit.{changed}"),
                "Change",
                Ok(()),
                move |view, w, cx| {
                    // A name that the server refused is still there, for the same one.
                    let again = view.picked("renamed") == Some(changed.as_str());
                    if !again || view.value("rename", cx).trim() == has {
                        view.take("rename", w, cx);
                    }
                    view.pick("editing", changed.to_string(), cx);
                },
            ),
            button(
                format!("delete.{deleted}"),
                "Delete",
                Ok(()),
                move |view, w, cx| {
                    let webhook = deleted.clone();
                    let delete: Act = Rc::new(move |view, _, cx| {
                        let webhook = webhook.clone();
                        change(view, DeleteWebhook { webhook }, cx);
                    });
                    let question = format!("Delete the webhook {asked}?");
                    let detail = "Its address stops working. What it posted stays.";
                    view.ask(&question, detail, "Delete", delete, w, cx);
                },
            ),
        ];
        form.row(one.id.as_str(), one.name.clone(), detail, buttons);
        if view.picked("editing") == Some(one.id.as_str()) {
            let (webhook, seen) = (one.id.clone(), one.name.clone());
            let rename: Act = Rc::new(move |view, _, cx| {
                let command = UpdateWebhook {
                    webhook: webhook.clone(),
                    name: Some(view.value("rename", cx)),
                    before_name: Some(seen.clone()),
                    channel: None,
                    before_channel: None,
                };
                change(view, command, cx);
                view.unpick("editing", cx);
                view.pick("renamed", webhook.to_string(), cx);
            });
            form.own(view, "rename", "Another name", Some(rename.clone()));
            form.main("rename.save", "Rename", true, rename);
            let (webhook, here) = (one.id.clone(), one.channel.as_str());
            let seen = one.channel.clone();
            form.choice(
                "move",
                "Posts in",
                &options,
                here,
                Ok(()),
                move |view, value, cx| {
                    let command = UpdateWebhook {
                        webhook: webhook.clone(),
                        name: None,
                        before_name: None,
                        channel: Id::new(value),
                        before_channel: Some(seen.clone()),
                    };
                    change(view, command, cx);
                    view.unpick("editing", cx);
                },
            );
        }
    }
    form.more(view, &question);
}

const LANGUAGES: [(&str, &str); 2] = [("typescript", "TypeScript"), ("python", "Python")];

fn language_key(language: Language) -> &'static str {
    match language {
        Language::Typescript => "typescript",
        Language::Python => "python",
    }
}
fn language_of(key: &str) -> Option<Language> {
    let all = [Language::Typescript, Language::Python];
    all.into_iter().find(|one| language_key(*one) == key)
}

const TEMPLATES: [(&str, &str); 2] = [
    ("hello", "A bot that answers !ping"),
    ("blank", "Nothing but the connection"),
];

pub fn runner(form: &mut Form, runner: &Runner) {
    let words = match (runner.hosting, runner.online) {
        (false, _) => "This server runs no bots. Run them elsewhere, with their API tokens.",
        (true, true) => "The bot runner is there.",
        (true, false) => {
            "The bot runner isn’t there now, so nothing starts or stops. Whoever runs this \
             server has to look."
        }
    };
    form.status("runner", words, runner.hosting && !runner.online);
}

pub fn bots(view: &mut View, form: &mut Form) {
    let can = may(view, form.cx, |rights| {
        rights.may(aulora_api::access::Permission::ManageBots)
    });
    if let Some(found) = form.answer(view, &GetRunner {}) {
        runner(form, &found);
    }
    if let Some(bots) = form.answer(view, &Bots {}) {
        if bots.is_empty() {
            form.muted("There are no bots yet.");
        }
        for bot in &bots {
            let to = Page::Bot(bot.id.clone());
            let face = form.face(view, &bot.user, 9);
            form.link_with(face, bot.id.as_str(), bot.name.clone(), state(bot), to);
        }
    }
    if can.is_err() {
        return form.why(can);
    }
    form.section("New bot");
    let make: Act = Rc::new(|view, _, cx| {
        // They stay until the bot is there, with a page of its own.
        let new = NewBot {
            name: view.value("bot", cx),
            about: view.value("about", cx),
            language: view
                .picked("language")
                .and_then(language_of)
                .unwrap_or(Language::Typescript),
            template: match view.picked("template") {
                Some("blank") => Template::Blank,
                _ => Template::Hello,
            },
        };
        view.drive(cx, |settings, accounts, now| {
            settings.create_bot(accounts, new, now)
        });
    });
    form.own(view, "bot", "Name", Some(make.clone()));
    let label = "Description, if you want";
    form.own(view, "about", label, Some(make.clone()));
    let language = view.picked("language").unwrap_or("typescript").to_owned();
    form.choice(
        "language",
        "Language",
        &LANGUAGES,
        &language,
        Ok(()),
        |view, value, cx| {
            view.pick("language", value.to_owned(), cx);
        },
    );
    let template = view.picked("template").unwrap_or("hello").to_owned();
    form.choice(
        "template",
        "Begin with",
        &TEMPLATES,
        &template,
        Ok(()),
        |view, value, cx| {
            view.pick("template", value.to_owned(), cx);
        },
    );
    form.muted("It starts switched off, and without any right.");
    form.main("bot.make", "Make the bot", true, make);
}

fn state(bot: &Bot) -> String {
    if let Some(lost) = words::lost(bot) {
        return lost.into();
    }
    if bot.stands_still {
        return words::STANDS_STILL.into();
    }
    if !bot.enabled {
        return "Switched off".into();
    }
    if bot.deployed.is_none() {
        return "On, and not hosted here".into();
    }
    let status = words::bot(bot.status);
    match &bot.status_message {
        Some(message) => format!("{status}. {message}"),
        None => status.to_owned(),
    }
}

pub fn bot(view: &mut View, id: &Id, form: &mut Form) {
    let Some(all) = form.answer(view, &Bots {}) else {
        return;
    };
    let Some(bot) = all.into_iter().find(|one| one.id == *id) else {
        form.text("This bot isn’t here any more.");
        return;
    };
    let can = may(view, form.cx, |rights| rights.bot(&bot));
    let name = bot.name.clone();
    if let Some(lost) = words::lost(&bot) {
        form.status("lost", lost, true);
    } else if bot.stands_still {
        form.status("stands-still", words::STANDS_STILL, true);
    }
    form.section("What it is");
    form.line(view, Field::Name, "Name", can);
    form.line(view, Field::About, "Description", can);
    form.save(view);
    let switched = bot.id.clone();
    let on = bot.enabled;
    form.switch(
        "enabled",
        "Switched on",
        "While it is off, no token of it works.",
        on,
        can,
        {
            move |view, enabled, cx| {
                let bot = switched.clone();
                change(view, SwitchBot { bot, enabled }, cx);
            }
        },
    );
    hosting(view, form, &bot, can);
    token(view, form, &bot, can);
    code(view, form, &bot, can);
    environment(view, form, &bot, can);
    grants(view, form, &bot, can);
    logs(view, form, &bot);

    form.section("Delete it");
    let id = bot.id;
    form.guarded("delete", "Delete bot…", can, move |view, w, cx| {
        let bot = id.clone();
        let delete: Act = Rc::new(move |view, _, cx| {
            change(view, DeleteBot { bot: bot.clone() }, cx);
        });
        let question = format!("Delete {name}?");
        let detail = "Its code, variables and tokens are gone for good. What it wrote stays.";
        view.ask(&question, detail, "Delete", delete, w, cx);
    });
}

fn hosting(view: &mut View, form: &mut Form, bot: &Bot, can: May) {
    form.section("Running it here");
    if let Some(found) = form.answer(view, &GetRunner {}) {
        runner(form, &found);
    }
    form.text(state(bot));
    match bot.deployed {
        Some(revision) => {
            let (restart, stop) = (bot.id.clone(), bot.id.clone());
            form.row(
                "deployed",
                format!("Revision {revision} is deployed"),
                format!("The newest is {}", bot.revision),
                vec![
                    button("restart", "Start again", can, move |view, _, cx| {
                        let bot = restart.clone();
                        change(view, RestartBot { bot }, cx);
                    }),
                    button("undeploy", "Stop hosting it", can, move |view, _, cx| {
                        change(view, Undeploy { bot: stop.clone() }, cx);
                    }),
                ],
            );
        }
        None if bot.lost.contains(&Lost::Code) => {
            let stop = bot.id.clone();
            let leave = button("undeploy", "Leave it so", can, move |view, _, cx| {
                change(view, Undeploy { bot: stop.clone() }, cx);
            });
            form.row(
                "deployed",
                "It ran here and stopped",
                "Look at a revision below to deploy it again.",
                vec![leave],
            );
        }
        None => form.muted("Nothing of it is deployed here."),
    }
    if let Some(revisions) = form.answer(
        view,
        &Revisions {
            bot: bot.id.clone(),
        },
    ) {
        for one in revisions.iter().take(10) {
            let by = called(view, &one.by, form.cx);
            let by = if one.mcp {
                format!("an AI client of {by}")
            } else {
                by
            };
            let (own, revision) = (bot.id.clone(), one.revision);
            let id = format!("look.{revision}");
            let look = button(id, "Look at it", Ok(()), move |view, _, cx| {
                look(view, &own, revision, cx);
            });
            let row = format!("revision.{}", one.revision);
            let detail = format!("{} · by {by}", moment(one.at));
            form.row(
                &row,
                format!("Revision {}", one.revision),
                detail,
                vec![look],
            );
        }
    }
}

fn token(view: &mut View, form: &mut Form, bot: &Bot, can: May) {
    form.section("API token");
    form.muted(words::NOT_THROUGH_A_BOT);
    revealed(view, form);
    let (renew, revoke) = (bot.id.clone(), bot.id.clone());
    let mut buttons = vec![button("token.new", "New token", can, move |view, _, cx| {
        let bot = renew.clone();
        view.drive(cx, |settings, accounts, now| {
            settings.renew_bot_token(accounts, bot, now)
        });
    })];
    let detail = match &bot.token_hint {
        Some(hint) => {
            buttons.push(button("token.revoke", "Revoke", can, move |view, _, cx| {
                let bot = revoke.clone();
                change(view, RevokeToken { bot }, cx);
            }));
            format!("Ends in {hint}. A new one takes its place at once.")
        }
        None if bot.lost.contains(&Lost::Token) => {
            buttons.push(button(
                "token.revoke",
                "It needs none",
                can,
                move |view, _, cx| {
                    let bot = revoke.clone();
                    change(view, RevokeToken { bot }, cx);
                },
            ));
            "The one that it had stopped.".into()
        }
        None => "None. A bot that runs elsewhere needs one.".into(),
    };
    form.row(
        "token",
        "For a program that runs elsewhere",
        detail,
        buttons,
    );
}

fn code(view: &mut View, form: &mut Form, bot: &Bot, can: May) {
    form.section("Code");
    let question = GetSource {
        bot: bot.id.clone(),
        revision: None,
    };
    let Some(source) = form.answer(view, &question) else {
        return;
    };
    form.muted("Saving makes a new revision. It runs only once somebody deploys it.");
    let (own, now) = (bot.id.clone(), language_key(source.revision.language));
    let base = Some(source.revision.revision);
    form.choice(
        "language",
        "Language",
        &LANGUAGES,
        now,
        can,
        move |view, value, cx| {
            let Some(language) = language_of(value).filter(|_| value != now) else {
                return;
            };
            let command = SaveFiles {
                bot: own.clone(),
                files: vec![],
                delete: vec![],
                language: Some(language),
                base,
            };
            change(view, command, cx);
        },
    );
    let entry = source.revision.language.entry();
    if source.files.iter().any(|file| file.path == entry) {
        form.muted(format!("It starts with {entry}."));
    } else {
        let words = format!("It starts with {entry}, and there is no such file. So it can’t run.");
        form.status("entry", words, true);
    }
    let open = view.picked("file").unwrap_or_default().to_owned();
    for file in &source.files {
        let shown = open == file.path;
        let (path, removed, own) = (file.path.clone(), file.path.clone(), bot.id.clone());
        let words = if shown { "Close" } else { "Open" };
        let buttons = vec![
            button(format!("file.{path}"), words, Ok(()), move |view, _, cx| {
                let next = if shown { String::new() } else { path.clone() };
                view.pick("file", next, cx);
            }),
            button(
                format!("file.delete.{removed}"),
                "Delete",
                can,
                move |view, _, cx| {
                    let command = SaveFiles {
                        bot: own.clone(),
                        files: vec![],
                        delete: vec![removed.clone()],
                        language: None,
                        base,
                    };
                    change(view, command, cx);
                },
            ),
        ];
        let size = format!("{} bytes", file.content.len());
        form.row(
            &format!("file.{}", file.path),
            file.path.clone(),
            size,
            buttons,
        );
        if shown {
            let field = Field::File(file.path.clone());
            form.code(view, field, file.path.clone(), can);
            form.save(view);
            if can.is_ok() {
                rename(view, form, &bot.id, &file.path);
            }
        }
    }
    if can.is_ok() {
        let own = bot.id.clone();
        let add: Act = Rc::new(move |view, w, cx| {
            let path = view.value("path", cx).trim().to_owned();
            view.drive(cx, |settings, accounts, now| {
                settings.add_file(accounts, &own, &path, now)
            });
            // What can't be a path stays there, to be corrected.
            if is_path(&path) {
                view.take("path", w, cx);
                view.pick("file", path, cx);
            }
        });
        form.own(
            view,
            "path",
            "New file, such as lib/words.ts",
            Some(add.clone()),
        );
        form.main("file.add", "Add the file", true, add);
    }
}

fn rename(view: &mut View, form: &mut Form, bot: &Id, path: &str) {
    let (bot, from) = (bot.clone(), path.to_owned());
    let rename: Act = Rc::new(move |view, w, cx| {
        let to = view.value("rename-file", cx).trim().to_owned();
        let unsaved = view.is_unsaved(&Field::File(from.clone()), cx);
        view.drive(cx, |settings, accounts, now| {
            settings.rename_file(accounts, &bot, &from, &to, now)
        });
        // Otherwise nothing was renamed, and what was typed stays in sight.
        if !unsaved && is_path(&to) {
            view.take("rename-file", w, cx);
            view.pick("file", to, cx);
        }
    });
    let label = "Another name for this file, such as lib/words.ts";
    form.own(view, "rename-file", label, Some(rename.clone()));
    form.main("file.rename", "Rename the file", true, rename);
}

fn environment(view: &mut View, form: &mut Form, bot: &Bot, can: May) {
    form.section("Variables");
    form.muted("Nobody can read a value again, only replace it.");
    let question = GetSource {
        bot: bot.id.clone(),
        revision: None,
    };
    let model = view.model.clone();
    let source = model.and_then(|model| {
        let settings = &model.read(form.cx).settings;
        settings.answer(&question).value.cloned()
    });
    let Some(source) = source else { return };
    for one in &source.env {
        let (own, name) = (bot.id.clone(), one.name.clone());
        let remove = button(format!("env.{name}"), "Remove", can, move |view, _, cx| {
            let command = SetEnv {
                bot: own.clone(),
                set: vec![],
                remove: vec![name.clone()],
            };
            change(view, command, cx);
        });
        let detail = if one.changed {
            "Not deployed yet"
        } else {
            "Deployed"
        };
        form.row(
            &format!("env.{}", one.name),
            one.name.clone(),
            detail,
            vec![remove],
        );
    }
    if can.is_err() {
        return;
    }
    let own = bot.id.clone();
    let set: Act = Rc::new(move |view, w, cx| {
        let name = view.take("env.name", w, cx).trim().to_owned();
        let value = view.take_secret("env.value", w, cx);
        let command = SetEnv {
            bot: own.clone(),
            set: vec![Setting {
                name,
                value: value.expose().to_owned(),
            }],
            remove: vec![],
        };
        change(view, command, cx);
    });
    form.own(view, "env.name", "Name of the variable", None);
    form.secret(view, "env.value", "Its value", Some(set.clone()));
    form.main("env.set", "Set the variable", true, set);
}

fn grants(view: &mut View, form: &mut Form, bot: &Bot, can: May) {
    form.section("Where it may be");
    // Until it is known nobody can say that it is nowhere.
    let question = GetGrants {
        bot: bot.id.clone(),
    };
    if form.answer(view, &question).is_none() {
        return;
    }
    let written = form.written(view, &Field::Places);
    let places = written.map_or(EVERYWHERE.to_owned(), |written| written.text);
    let everywhere = places == EVERYWHERE;
    let note = "It still needs the right to see them.";
    form.switch(
        "places",
        "In every channel",
        note,
        everywhere,
        can,
        |view, on, cx| {
            let text = if on { EVERYWHERE } else { "" };
            view.write(Field::Places, text.to_owned(), cx);
        },
    );
    if !everywhere {
        let channels = about(view, form.cx, |account, _| {
            let all = account.lists.channels().filter(|one| !one.kind.is_direct());
            let all = all.map(|one| (one.id.clone(), account.lists.title(one)));
            all.collect::<Vec<_>>()
        });
        let own: Vec<String> = places.split_whitespace().map(str::to_owned).collect();
        for (id, name) in channels.unwrap_or_default() {
            let on = own.iter().any(|one| one == id.as_str());
            let own = own.clone();
            let key = format!("place.{id}");
            form.switch(
                &key,
                format!("# {name}"),
                "",
                on,
                can,
                move |view, on, cx| {
                    let mut next = own.clone();
                    next.retain(|one| one != id.as_str());
                    if on {
                        next.push(id.to_string());
                    }
                    view.write(Field::Places, next.join(" "), cx);
                },
            );
        }
    }
    form.section("What it may do");
    let written = form.written(view, &Field::Rights);
    let now = written.and_then(|written| parse_rights(&written.text));
    let now: Permissions = now.unwrap_or(bot.grants);
    rights(view, form, now, |rights, permission| {
        can.and_then(|()| rights.give_bot(permission))
    });
    form.save(view);
}

fn logs(view: &mut View, form: &mut Form, bot: &Bot) {
    form.section("What it wrote");
    form.muted(words::A_LOG_CAN_QUOTE);
    let question = Logs {
        bot: bot.id.clone(),
        limit: None,
    };
    let Some(lines) = form.answer(view, &question) else {
        return;
    };
    if lines.is_empty() {
        form.muted("Nothing yet.");
        return;
    }
    let text = lines.iter().map(|line| {
        let from = match line.stream {
            Output::Stdout => "",
            Output::Stderr => "error: ",
            Output::System => "runner: ",
        };
        format!("{}  {from}{}", moment(line.at), line.text)
    });
    let text: Vec<String> = text.collect();
    // The newest say what is wrong now. All of them can be copied.
    for line in text.iter().rev().take(50).rev() {
        form.muted(line.clone());
    }
    let all = text.join("\n");
    form.button(
        "logs.copy",
        "Copy all of it",
        Kind::Other,
        move |view, _, cx| {
            view.copy(&all, cx);
        },
    );
}

const SCOPES: [(&str, &str); 2] = [
    ("read", "Look at bots"),
    ("write", "Also make bots and new revisions"),
];

pub fn tokens(view: &mut View, form: &mut Form) {
    form.text(
        "With such a token an AI client works on bots in your name. It never deploys one: a \
         person does that.",
    );
    revealed(view, form);
    let bots = form.answer(view, &Bots {}).unwrap_or_default();
    form.section("New token");
    let make: Act = Rc::new(|view, w, cx| {
        let name = view.take("token", w, cx);
        let scope = match view.picked("scope") {
            Some("write") => McpScope::Write,
            _ => McpScope::Read,
        };
        let days = view.picked("days").and_then(|days| days.parse().ok());
        let bot = view.picked("only").and_then(Id::new);
        let days = days.unwrap_or(MCP_DAYS[1]);
        view.drive(cx, |settings, accounts, now| {
            let only = bot.map(|bot| vec![bot]);
            settings.create_client_token(accounts, &name, scope, only, days, now)
        });
    });
    form.own(view, "token", "Name", Some(make.clone()));
    let scope = view.picked("scope").unwrap_or("read").to_owned();
    form.choice(
        "scope",
        "What it can do",
        &SCOPES,
        &scope,
        Ok(()),
        |view, value, cx| {
            view.pick("scope", value.to_owned(), cx);
        },
    );
    let mut options = vec![("", "Every bot, also later ones")];
    options.extend(bots.iter().map(|bot| (bot.id.as_str(), bot.name.as_str())));
    let only = view.picked("only").unwrap_or_default().to_owned();
    form.choice(
        "only",
        "Which bots",
        &options,
        &only,
        Ok(()),
        |view, value, cx| {
            view.pick("only", value.to_owned(), cx);
        },
    );
    let days = MCP_DAYS.map(|days| (days.to_string(), format!("{days} days")));
    let options: Vec<(&str, &str)> = days
        .iter()
        .map(|(days, words)| (days.as_str(), words.as_str()))
        .collect();
    let chosen = view.picked("days").unwrap_or(options[1].0).to_owned();
    form.choice(
        "days",
        "Works for",
        &options,
        &chosen,
        Ok(()),
        |view, value, cx| {
            view.pick("days", value.to_owned(), cx);
        },
    );
    form.main("token.make", "Make the token", true, make);

    form.section("Tokens");
    let Some(tokens) = form.answer(view, &McpTokens {}) else {
        return;
    };
    if tokens.is_empty() {
        form.muted("None yet.");
    }
    for one in &tokens {
        let by = called(view, &one.created_by, form.cx);
        let can = match one.scope {
            McpScope::Read => "Looks at",
            McpScope::Write => "Changes",
        };
        let which = match &one.bots {
            None => "every bot".to_owned(),
            Some(own) => {
                let names = bots.iter().filter(|bot| own.contains(&bot.id));
                let names: Vec<&str> = names.map(|bot| bot.name.as_str()).collect();
                if names.is_empty() {
                    "bots that aren’t here any more".to_owned()
                } else {
                    names.join(", ")
                }
            }
        };
        let used = one.last_used_at.map(moment);
        let used = used.map_or("never used".to_owned(), |at| format!("last used {at}"));
        let until = moment(one.expires_at);
        let until = if one.expires_at > view.server_time(form.cx) {
            format!("until {until}")
        } else {
            format!("stopped working {until}")
        };
        let detail = format!("{can} {which} · by {by} · {used} · {until}");
        let id = one.id.clone();
        let revoke = button(
            format!("revoke.{id}"),
            "Revoke",
            Ok(()),
            move |view, _, cx| {
                change(view, RevokeMcpToken { id: id.clone() }, cx);
            },
        );
        let name = format!("{}, ends in {}", one.name, one.hint);
        form.row(one.id.as_str(), name, detail, vec![revoke]);
    }
}
