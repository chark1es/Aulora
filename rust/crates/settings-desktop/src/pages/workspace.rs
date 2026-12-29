//! The workspace itself, its channels and categories.

use aulora_api::{
    Id,
    access::{
        AddChannelMember, ArchiveChannel, ArrangeCategories, Category, Channel, ChannelKind,
        ChannelMembers, CreateCategory, DeleteCategory, GetSettings, MoveChannel, Override,
        Permission, Permissions, RemoveChannelMember, SetAddon, SetPrivate, Settings as Switches,
        Staying, Target, UpdateSettings, UpdateWorkspace,
    },
};
use aulora_settings::{
    Field, Grants, May, Page, UNCHANGED,
    features::{self, Equipment},
    kept_out, words,
};
use aulora_ui_gpui::kit::Kind;
use std::rc::Rc;

use super::{
    about,
    account::{change, picture},
    called, may,
};
use crate::{
    form::{Form, button},
    view::{Act, View},
};

type Switch = (
    &'static str,
    &'static str,
    fn(&Switches) -> bool,
    fn(bool) -> UpdateSettings,
);

/// Everything about joining and calls that is on or off.
const SWITCHES: [Switch; 7] = [
    (
        "People can create an account",
        "Only on this server, and only with the domains below.",
        |now| now.signup_enabled,
        |on| UpdateSettings {
            signup_enabled: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Only people with an invite can join",
        "Those whose address is on the list can join without one.",
        |now| now.invite_only,
        |on| UpdateSettings {
            invite_only: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Calls",
        "",
        |now| now.voice_enabled,
        |on| UpdateSettings {
            voice_enabled: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Cameras in calls",
        "",
        |now| now.video_enabled,
        |on| UpdateSettings {
            video_enabled: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Shared screens in calls",
        "",
        |now| now.screen_share_enabled,
        |on| UpdateSettings {
            screen_share_enabled: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Pictures in the small call window",
        "Turn this off only if that window has a fault. It then shows names instead.",
        |now| now.pip_video_enabled,
        |on| UpdateSettings {
            pip_video_enabled: Some(on),
            ..UNCHANGED
        },
    ),
    (
        "Lower video on a poor connection",
        "Turn this off only if cameras get worse or go off for no reason.",
        |now| now.video_reduction_enabled,
        |on| UpdateSettings {
            video_reduction_enabled: Some(on),
            ..UNCHANGED
        },
    ),
];

pub fn workspace(view: &mut View, form: &mut Form) {
    let can = may(view, form.cx, |rights| {
        rights.may(Permission::ManageWorkspace)
    });
    let logo = about(view, form.cx, |account, _| {
        let workspace = account.lists.workspace();
        workspace.is_some_and(|workspace| workspace.logo.is_some())
    });
    form.section("Name and look");
    form.line(view, Field::Name, "Name", can);
    form.lines(view, Field::About, "Description", can);
    let settings = form.answer(view, &GetSettings {});
    if settings.is_some() {
        form.line(
            view,
            Field::Domains,
            "Email domains that may create an account, such as example.com. Empty allows all",
            can,
        );
        form.line(
            view,
            Field::CallLimit,
            "Most people in one call, 2 to 50",
            can,
        );
        let owns = may(view, form.cx, |rights| rights.owns());
        form.line(
            view,
            Field::AuditDays,
            "Days that the audit log is kept. 0 keeps it forever",
            owns,
        );
    }
    form.save(view);
    if can.is_ok() {
        let now = form.logo(view);
        picture(form, now, "Logo", &Page::Workspace, logo == Ok(true));
        form.guarded("icon", "Draw another icon", can, |view, _, cx| {
            // Any text gives an icon of its own, for as long as there is no logo.
            let seed = view.new_id(cx);
            let command = UpdateWorkspace {
                name: None,
                description: None,
                icon_seed: seed.map(|seed| seed.to_string()),
                before_name: None,
                before_description: None,
            };
            change(view, command, cx);
        });
    }

    let Some(settings) = settings else { return };
    form.section("Joining and calls");
    let model = view.model.clone();
    let equipment = |form: &Form, ask: &dyn Fn(&Equipment) -> Option<String>| {
        ask(&model.as_ref()?.read(form.cx).settings.equipment())
    };
    if let Some(reason) = equipment(form, &|server| server.no_calls()) {
        form.status("no-calls", reason, false);
    }
    for (words, note, read, write) in SWITCHES {
        form.switch(
            words,
            words,
            note,
            read(&settings),
            can,
            move |view, on, cx| {
                change(view, write(on), cx);
            },
        );
    }
    form.section("Parts of Aulora");
    form.muted("Whoever sees one of these also needs the rights for it.");
    form.muted("Nothing is deleted when you switch one off. It is there again later.");
    for addon in words::ADDONS {
        let (name, on) = (words::addon(addon), settings.addons.contains(&addon));
        // One that is on can always be switched off.
        let lacks = equipment(form, &|server| server.lacks(addon)).filter(|_| !on);
        let reason = can.err().map(|why| why.message()).or(lacks);
        let note = features::about(addon);
        form.switch_unless(name, name, note, on, reason, move |view, enabled, cx| {
            change(view, SetAddon { addon, enabled }, cx);
        });
    }
}

const KINDS: [(&str, &str); 3] = [
    ("text", "Text"),
    ("announcement", "Announcements"),
    ("voice", "Voice"),
];

fn kind_of(value: &str) -> ChannelKind {
    match value {
        "announcement" => ChannelKind::Announcement,
        "voice" => ChannelKind::Voice,
        _ => ChannelKind::Text,
    }
}

fn describe(channel: &Channel) -> String {
    let mut words = vec![match channel.kind {
        ChannelKind::Announcement => "Announcements",
        ChannelKind::Voice => "Voice",
        _ => "Text",
    }];
    if channel.private {
        words.push("private");
    }
    if channel.archived {
        words.push("archived");
    }
    words.join(", ")
}

pub fn channels(view: &mut View, form: &mut Form) {
    let can = may(view, form.cx, |rights| {
        rights.may(Permission::ManageChannels)
    });
    let lists = about(view, form.cx, |account, _| {
        let own = account.lists.channels().filter(|one| !one.kind.is_direct());
        let mut channels: Vec<Channel> = own.cloned().collect();
        channels.sort_by_key(|one| (one.archived, one.position));
        (channels, account.lists.categories().to_vec())
    });
    let Ok((channels, categories)) = lists else {
        return;
    };
    if can.is_ok() {
        form.section("New channel");
        let make: Act = Rc::new(|view, w, cx| {
            let name = view.take("channel", w, cx);
            let kind = kind_of(view.picked("kind").unwrap_or_default());
            let private = view.picked("private").map(|_| vec![]);
            view.drive(cx, |settings, accounts, now| {
                settings.create_channel(accounts, &name, kind, None, private, now)
            });
        });
        form.own(view, "channel", "Name", Some(make.clone()));
        let kind = view.picked("kind").unwrap_or("text").to_owned();
        form.choice("kind", "Kind", &KINDS, &kind, Ok(()), |view, value, cx| {
            view.pick("kind", value.to_owned(), cx);
        });
        let private = view.picked("private").is_some();
        let note = "Only people who are let in can see it.";
        form.switch(
            "private",
            "Private",
            note,
            private,
            Ok(()),
            |view, on, cx| {
                if on {
                    view.pick("private", "yes".into(), cx);
                } else {
                    view.unpick("private", cx);
                }
            },
        );
        form.main("channel.make", "Make the channel", true, make);
    } else {
        form.why(can);
    }

    let mut groups: Vec<(Option<&Category>, &str)> = vec![(None, "Without a category")];
    groups.extend(categories.iter().map(|one| (Some(one), one.name.as_str())));
    let order: Vec<Id> = categories.iter().map(|one| one.id.clone()).collect();
    form.section("Channels");
    for (category, name) in groups {
        let own = category.map(|one| &one.id);
        let inside: Vec<_> = channels
            .iter()
            .filter(|one| one.category.as_ref() == own)
            .collect();
        match category {
            Some(category) => {
                let at = order.iter().position(|id| *id == category.id);
                let mut buttons = vec![];
                for (words, step) in [("Up", -1_isize), ("Down", 1)] {
                    let to = at.and_then(|at| at.checked_add_signed(step));
                    let to = to.filter(|to| *to < order.len());
                    if let Some((at, to)) = at.zip(to) {
                        let mut categories = order.clone();
                        categories.swap(at, to);
                        let id = format!("{words}.{}", category.id);
                        buttons.push(button(id, words, can, move |view, _, cx| {
                            let categories = categories.clone();
                            change(view, ArrangeCategories { categories }, cx);
                        }));
                    }
                }
                let to = Page::Category(category.id.clone());
                let id = format!("change.{}", category.id);
                buttons.push(button(id, "Change", can, move |view, _, cx| {
                    view.go(to.clone(), Some(Page::Channels), cx);
                }));
                let detail = match inside.len() {
                    1 => "Category with 1 channel".to_owned(),
                    count => format!("Category with {count} channels"),
                };
                form.row(category.id.as_str(), name.to_owned(), detail, buttons);
            }
            None if inside.is_empty() => {}
            None => form.muted(name.to_owned()),
        }
        for channel in inside {
            let name = channel.name.clone().unwrap_or_default();
            let to = Page::Channel(channel.id.clone());
            form.link(
                channel.id.as_str(),
                format!("# {name}"),
                describe(channel),
                to,
            );
        }
    }

    if can.is_ok() {
        form.section("New category");
        let make: Act = Rc::new(|view, w, cx| {
            let name = view.take("category", w, cx);
            change(view, CreateCategory { name }, cx);
        });
        form.own(view, "category", "Name", Some(make.clone()));
        form.main("category.make", "Make the category", true, make);
    }
}

pub fn channel(view: &mut View, id: &Id, form: &mut Form) {
    let found = about(view, form.cx, |account, rights| {
        let channel = account.lists.channel(id)?;
        let others = account.lists.channels();
        let same = |one: &&Channel| {
            one.category == channel.category && !one.kind.is_direct() && !one.archived
        };
        let mut order: Vec<_> = others
            .filter(same)
            .map(|one| (one.position, one.id.clone()))
            .collect();
        order.sort();
        let order: Vec<Id> = order.into_iter().map(|(_, id)| id).collect();
        Some((channel.clone(), rights.channel(channel), order))
    });
    let Ok(Some((channel, can, order))) = found else {
        return;
    };
    form.muted(describe(&channel));
    form.line(view, Field::Name, "Name", can);
    form.lines(view, Field::About, "Topic", can);
    form.save(view);

    form.section("Place");
    let categories = about(view, form.cx, |account, _| {
        account.lists.categories().to_vec()
    });
    let categories = categories.unwrap_or_default();
    let mut options = vec![("", "None")];
    options.extend(
        categories
            .iter()
            .map(|one| (one.id.as_str(), one.name.as_str())),
    );
    let here = channel.category.as_ref().map_or("", Id::as_str);
    let own = id.clone();
    form.choice(
        "category",
        "Category",
        &options,
        here,
        can,
        move |view, value, cx| {
            let command = MoveChannel {
                channel: own.clone(),
                category: Id::new(value),
                before: None,
            };
            change(view, command, cx);
        },
    );
    let at = order.iter().position(|one| one == id);
    let place = |before: Option<Id>| MoveChannel {
        channel: id.clone(),
        category: channel.category.clone(),
        before,
    };
    let mut moves = vec![];
    if let Some(at) = at.filter(|at| *at > 0) {
        moves.push(("Up", place(order.get(at - 1).cloned())));
    }
    if let Some(at) = at.filter(|at| at + 1 < order.len()) {
        // In front of the one after the next, or at the end.
        moves.push(("Down", place(order.get(at + 2).cloned())));
    }
    if !moves.is_empty() {
        let buttons = moves.into_iter().map(|(words, command)| {
            button(words, words, can, move |view, _, cx| {
                change(view, command.clone(), cx);
            })
        });
        form.buttons(buttons.collect());
    }

    form.section("Who can see it");
    let own = id.clone();
    let (note, unread) = if channel.private {
        (words::OPENED, None)
    } else {
        let note = "Only people who are let in can see it, and nobody else knows that it exists.";
        (note, stays(view, id, can, form))
    };
    let reason = can.err().map(|why| why.message()).or(unread);
    form.switch_unless(
        "private",
        "Private",
        if can.is_ok() { note } else { "" },
        channel.private,
        reason,
        move |view, on, cx| {
            let command = SetPrivate {
                channel: own.clone(),
                private: on,
                members: vec![],
            };
            change(view, command, cx);
        },
    );
    if channel.private {
        members(view, id, can, form);
    }
    out(view, id, can, form);
    overrides(view, can, form);

    form.section("Put it away");
    let (own, archived) = (id.clone(), channel.archived);
    let words = if archived { "Restore" } else { "Archive" };
    form.muted("An archived channel can still be read, and nobody can write in it.");
    form.guarded("archive", words, can, move |view, _, cx| {
        let command = ArchiveChannel {
            channel: own.clone(),
            archived: !archived,
        };
        change(view, command, cx);
    });
}

/// Says who stays in a channel that becomes private. Nobody closes one without having read
/// that, so until it is here this returns what to wait for.
fn stays(view: &View, channel: &Id, can: May, form: &mut Form) -> Option<String> {
    // Only those who manage the channel may ask.
    can.ok()?;
    let question = Staying {
        channel: channel.clone(),
    };
    let people = form.answer(view, &question);
    let words = people.and_then(|people| {
        about(view, form.cx, |account, _| words::staying(&people, account)).ok()
    });
    let Some(words) = words else {
        return Some("First you can read here who stays in it.".to_owned());
    };
    form.muted(format!("If you make this channel private: {words}"));
    None
}

fn members(view: &mut View, channel: &Id, can: May, form: &mut Form) {
    let question = ChannelMembers {
        channel: channel.clone(),
        before: None,
    };
    let Some(members) = form.list(view, &question) else {
        return;
    };
    for person in &members {
        let (channel, user) = (channel.clone(), person.clone());
        let id = format!("out.{person}");
        let remove = button(id, "Remove", can, move |view, _, cx| {
            let command = RemoveChannelMember {
                channel: channel.clone(),
                user: user.clone(),
            };
            change(view, command, cx);
        });
        let name = called(view, person, form.cx);
        form.person(view, person, name, "", vec![remove]);
    }
    form.more(view, &question);
    let channel = channel.clone();
    choose_person(
        view,
        form,
        ("let-in", "Let someone in"),
        &members,
        can,
        move |view, user, cx| {
            let channel = channel.clone();
            change(view, AddChannelMember { channel, user }, cx);
        },
    );
}

/// Those who can't see this channel, whatever their roles allow.
fn out(view: &mut View, channel: &Id, can: May, form: &mut Form) {
    form.section("Kept out");
    form.muted("They can’t see this channel, whatever their roles allow.");
    let page = Page::Channel(channel.clone());
    let known = view.model.as_ref().and_then(|model| {
        let overrides = model.read(form.cx).settings.overrides(&page);
        overrides.map(|overrides| kept_out(overrides))
    });
    let Some(people) = known else {
        form.status("out.loading", "Loading…", false);
        return;
    };
    if people.is_empty() {
        form.muted("Nobody.");
    }
    let owners = about(view, form.cx, |account, _| {
        let workspace = account.lists.workspace();
        workspace.map_or(vec![], |workspace| workspace.owners.clone())
    });
    let owners = owners.unwrap_or_default();
    let keep = |out: bool| {
        let channel = channel.clone();
        move |view: &mut View, user: Id, cx: &mut gpui::Context<View>| {
            view.drive(cx, |settings, accounts, now| {
                settings.keep_out(accounts, &channel, &user, out, now)
            });
        }
    };
    for person in &people {
        let (act, user) = (keep(false), person.clone());
        let id = format!("back.{person}");
        let back = button(id, "Let them in again", can, move |view, _, cx| {
            act(view, user.clone(), cx);
        });
        // Someone can become an owner afterwards.
        let detail = if owners.contains(person) {
            "An owner, so they see it all the same."
        } else {
            ""
        };
        let name = called(view, person, form.cx);
        let face = form.face(view, person, 9);
        form.row_with(face, &format!("out.{person}"), name, detail, vec![back]);
    }
    let without: Vec<Id> = people.into_iter().chain(owners).collect();
    let field = ("keep-out", "Keep someone out");
    choose_person(view, form, field, &without, can, keep(true));
}

/// Finds one of the people whose names are here, by a part of the name.
pub fn choose_person(
    view: &mut View,
    form: &mut Form,
    (key, label): (&'static str, &'static str),
    without: &[Id],
    can: May,
    act: impl Fn(&mut View, Id, &mut gpui::Context<View>) + 'static,
) {
    if can.is_err() {
        return form.why(can);
    }
    form.own(view, key, label, None);
    let typed = view.value(key, form.cx).trim().to_lowercase();
    if typed.is_empty() {
        return;
    }
    let found = about(view, form.cx, |account, _| {
        let all = account.lists.people();
        let all =
            all.filter(|(id, name)| name.to_lowercase().contains(&typed) && !without.contains(id));
        let all = all.map(|(id, name)| (id.clone(), name.to_owned()));
        all.take(8).collect::<Vec<_>>()
    });
    let found = found.unwrap_or_default();
    if found.is_empty() {
        form.status(
            &format!("{key}.none"),
            "Nobody here has a name like that.",
            false,
        );
    }
    let act = Rc::new(act);
    let buttons = found.into_iter().map(|(id, name)| {
        let act = act.clone();
        button(format!("{key}.{id}"), name, Ok(()), move |view, w, cx| {
            view.take(key, w, cx);
            act(view, id.clone(), cx);
        })
    });
    form.buttons(buttons.collect());
}

pub fn category(view: &mut View, id: &Id, form: &mut Form) {
    let can = may(view, form.cx, |rights| {
        rights.may(Permission::ManageChannels)
    });
    form.line(view, Field::Name, "Name", can);
    form.save(view);
    overrides(view, can, form);
    form.section("Delete it");
    form.muted("Its channels stay, without a category.");
    let id = id.clone();
    form.guarded("delete", "Delete category…", can, move |view, w, cx| {
        let category = id.clone();
        let delete: Act = Rc::new(move |view, _, cx| {
            let category = category.clone();
            change(view, DeleteCategory { category }, cx);
            view.go(Page::Channels, None, cx);
        });
        let (question, detail) = ("Delete this category?", "Its channels stay, without one.");
        view.ask(question, detail, "Delete", delete, w, cx);
    });
}

fn field_for(target: &Target) -> Field {
    match target {
        Target::Role(id) => Field::ForRole(id.clone()),
        Target::Member(id) => Field::ForMember(id.clone()),
    }
}

const ANSWERS: [(&str, &str); 3] = [
    ("", "As elsewhere"),
    ("allow", "Allowed"),
    ("deny", "Refused"),
];

/// What roles and people may do here, unlike elsewhere.
fn overrides(view: &mut View, can: May, form: &mut Form) {
    let model = view.model.clone();
    let page = view.page().cloned();
    let known: Option<Vec<Override>> = model.zip(page).and_then(|(model, page)| {
        let settings = &model.read(form.cx).settings;
        settings.overrides(&page).cloned()
    });
    form.section("Different rights here");
    let Some(known) = known else {
        form.status("overrides", "Loading…", false);
        return;
    };
    let roles = about(view, form.cx, |account, _| account.lists.roles().to_vec());
    let roles = roles.unwrap_or_default();
    let mut targets: Vec<(Target, String)> = roles
        .iter()
        .map(|role| (Target::Role(role.id.clone()), role.name.clone()))
        .collect();
    for one in &known {
        if let Target::Member(id) = &one.target {
            targets.push((one.target.clone(), called(view, id, form.cx)));
        }
    }
    // Someone who was just chosen, and has nothing of their own yet.
    let new = view.picked("member").and_then(Id::new);
    if let Some(id) = new.map(Target::Member)
        && !targets.iter().any(|(known, _)| *known == id)
        && let Target::Member(user) = &id
    {
        let name = called(view, user, form.cx);
        targets.push((id, name));
    }
    let open = view.picked("override").unwrap_or_default().to_owned();
    for (target, name) in &targets {
        let field = field_for(target);
        let text = form.written(view, &field).map(|written| written.text);
        let grants = text
            .and_then(|text| Grants::parse(&text))
            .unwrap_or_default();
        let key = format!("{field:?}");
        let shown = open == key;
        let detail = match (grants.allow.is_empty(), grants.deny.is_empty()) {
            (true, true) => "As elsewhere",
            (false, true) => "Some rights are allowed",
            (true, false) => "Some rights are refused",
            (false, false) => "Some rights are allowed, some refused",
        };
        let words = if shown { "Close" } else { "Change" };
        let own = key.clone();
        let toggle = button(format!("open.{key}"), words, Ok(()), move |view, _, cx| {
            let next = if shown { String::new() } else { own.clone() };
            view.pick("override", next, cx);
        });
        let face = match target {
            Target::Member(user) => form.face(view, user, 9),
            Target::Role(_) => None,
        };
        form.row_with(face, &key, name.clone(), detail, vec![toggle]);
        if shown {
            each_right(&field, grants, can, form);
        }
    }
    form.save(view);
    let without: Vec<Id> = targets
        .iter()
        .filter_map(|(target, _)| match target {
            Target::Member(id) => Some(id.clone()),
            Target::Role(_) => None,
        })
        .collect();
    choose_person(
        view,
        form,
        ("override-for", "Add a person"),
        &without,
        can,
        |view, id, cx| {
            let field = Field::ForMember(id.clone());
            view.pick("member", id.to_string(), cx);
            view.pick("override", format!("{field:?}"), cx);
        },
    );
}

fn each_right(field: &Field, grants: Grants, can: May, form: &mut Form) {
    for permission in words::PLACE_RIGHTS {
        let one = Permissions::of(&[permission]);
        let now = if grants.deny.contains(permission) {
            "deny"
        } else if grants.allow.contains(permission) {
            "allow"
        } else {
            ""
        };
        let field = field.clone();
        let id = format!("{field:?}.{permission:?}");
        let label = words::right(permission);
        form.choice(&id, label, &ANSWERS, now, can, move |view, value, cx| {
            let set = |on: bool, set: Permissions| {
                if on { set.with(one) } else { set.without(one) }
            };
            let next = Grants {
                allow: set(value == "allow", grants.allow),
                deny: set(value == "deny", grants.deny),
            };
            view.write(field.clone(), next.text(), cx);
        });
    }
    let field = field.clone();
    form.button(
        "reset",
        "Everything as elsewhere",
        Kind::Other,
        move |view, _, cx| {
            view.write(field.clone(), String::new(), cx);
        },
    );
}
