//! Roles, members, invites, bans and the audit log.

use aulora_account::Lists;
use aulora_api::{
    Id,
    access::{
        AllowAddress, Allowlist, ArrangeRoles, AssignRole, BanUser, Bans, DeleteInvite, DeleteRole,
        Demote, DisallowAddress, EVERYONE, Expiry, Explain, Invite, InviteKind, InviteStatus,
        Invites, Kick, MemberView, Permission, Permissions, Promote, RevokeInvite, Role, Scope,
        TimeOut, UnassignRole, Unban, UpdateRole,
    },
    identity::RecoverFactor,
    people::{GetProfile, Person},
};
use aulora_settings::{
    Field, Filter, May, NewInvite, Page, Why, parse_rights,
    terms::{BANS, TIMEOUTS, bad_code, uses},
    words::{
        self,
        audit::{self, Speaker},
    },
};
use aulora_ui_gpui::kit::Kind;
use std::rc::Rc;

use super::{
    about,
    account::{change, revealed},
    called, may,
};
use crate::{
    form::{Button, Form, button},
    view::{Act, View},
    when::{day, moment},
};

const DAY: i64 = 24 * 60 * 60 * 1000;

/// The highest first.
fn all_roles(view: &View, form: &Form) -> Vec<Role> {
    let roles = about(view, form.cx, |account, _| account.lists.roles().to_vec());
    let mut roles = roles.unwrap_or_default();
    roles.sort_by_key(|role| std::cmp::Reverse(role.position));
    roles
}

pub fn roles(view: &mut View, form: &mut Form) {
    let can = may(view, form.cx, |rights| rights.may(Permission::ManageRoles));
    let roles = all_roles(view, form);
    form.text("A higher role goes before the ones below it. Everybody has the last one.");
    // Those that this person may move, in their order.
    let below: Vec<Id> = about(view, form.cx, |_, rights| {
        let own = roles.iter().filter(|role| rights.delete_role(role).is_ok());
        own.map(|role| role.id.clone()).collect()
    })
    .unwrap_or_default();
    for role in &roles {
        let at = below.iter().position(|id| *id == role.id);
        let mut buttons = vec![];
        for (words, step) in [("Up", -1_isize), ("Down", 1)] {
            let to = at.and_then(|at| at.checked_add_signed(step));
            let to = to.filter(|to| *to < below.len());
            if let Some((at, to)) = at.zip(to) {
                let mut roles = below.clone();
                roles.swap(at, to);
                let id = format!("{words}.{}", role.id);
                let before = below.clone();
                buttons.push(button(id, words, can, move |view, _, cx| {
                    let command = ArrangeRoles {
                        roles: roles.clone(),
                        before: Some(before.clone()),
                    };
                    change(view, command, cx);
                }));
            }
        }
        let to = Page::Role(role.id.clone());
        let id = format!("change.{}", role.id);
        buttons.push(button(id, "Open", Ok(()), move |view, _, cx| {
            view.go(to.clone(), Some(Page::Roles), cx);
        }));
        let color = role.color.as_deref().unwrap_or("No color");
        let mut detail = color.to_owned();
        if role.hoisted {
            detail.push_str(", shown separately");
        }
        form.row(role.id.as_str(), role.name.clone(), detail, buttons);
    }
    if can.is_err() {
        return form.why(can);
    }
    form.section("New role");
    let make: Act = Rc::new(|view, w, cx| {
        let name = view.take("role", w, cx);
        view.drive(cx, |settings, accounts, now| {
            settings.create_role(accounts, &name, now)
        });
    });
    form.own(view, "role", "Name", Some(make.clone()));
    form.main("role.make", "Make the role", true, make);
}

pub fn role(view: &mut View, id: &Id, form: &mut Form) {
    let found = about(view, form.cx, |account, rights| {
        let role = account.lists.roles().iter().find(|role| role.id == *id)?;
        let can = (
            rights.role(role),
            rights.role_rights(role),
            rights.delete_role(role),
        );
        Some((role.clone(), can))
    });
    let Ok(Some((role, (can, gives, deletes)))) = found else {
        return;
    };
    let everyone = role.id.as_str() == EVERYONE;
    form.line(view, Field::Name, "Name", can);
    form.line(
        view,
        Field::Color,
        "Color, such as #e07a4f. Empty is none",
        can,
    );
    form.save(view);
    if !everyone {
        let update = |hoisted, mentionable| UpdateRole {
            role: id.clone(),
            name: None,
            color: None,
            hoisted,
            mentionable,
            before_name: None,
            before_color: None,
        };
        let command = update(Some(!role.hoisted), None);
        let note = "Its members have a heading of their own in the list of people.";
        form.switch(
            "hoisted",
            "Show separately",
            note,
            role.hoisted,
            can,
            move |view, _, cx| {
                change(view, command.clone(), cx);
            },
        );
        let command = update(None, Some(!role.mentionable));
        let on = role.mentionable;
        form.switch(
            "mentionable",
            "People can mention it",
            "",
            on,
            can,
            move |view, _, cx| {
                change(view, command.clone(), cx);
            },
        );
    }

    form.section("What it allows");
    form.why(gives);
    let written = form.written(view, &Field::Rights);
    let now = written.and_then(|written| parse_rights(&written.text));
    let now = now.unwrap_or(role.permissions);
    rights(view, form, now, |rights, permission| {
        // Whoever keeps a right that is there already gives nothing.
        if role.permissions.contains(permission) {
            gives
        } else {
            gives.and_then(|()| rights.give(Permissions::of(&[permission])))
        }
    });
    form.save(view);

    if !everyone {
        form.section("Delete it");
        let id = id.clone();
        form.guarded("delete", "Delete role…", deletes, move |view, w, cx| {
            let role = id.clone();
            let delete: Act = Rc::new(move |view, _, cx| {
                change(view, DeleteRole { role: role.clone() }, cx);
            });
            let question = format!("Delete the role {}?", role_name(view, &id, cx));
            let detail = "Everyone who has it loses what it allows.";
            view.ask(&question, detail, "Delete", delete, w, cx);
        });
    }
}

fn role_name(view: &View, id: &Id, cx: &gpui::App) -> String {
    let name = about(view, cx, |account, _| {
        let role = account.lists.roles().iter().find(|role| role.id == *id);
        role.map(|role| role.name.clone())
    });
    name.ok().flatten().unwrap_or_default()
}

/// A switch for each right. They change [`Field::Rights`], which is saved with the rest.
pub fn rights(
    view: &View,
    form: &mut Form,
    now: Permissions,
    may_give: impl Fn(&aulora_settings::Rights, Permission) -> May,
) {
    for (group, rights) in words::RIGHTS {
        form.muted(group);
        for (permission, label) in rights {
            let permission = *permission;
            let can = may(view, form.cx, |rights| may_give(rights, permission));
            let one = Permissions::of(&[permission]);
            let id = format!("right.{permission:?}");
            let on = now.contains(permission);
            let note = words::about_right(permission).unwrap_or_default();
            form.switch(&id, *label, note, on, can, move |view, on, cx| {
                let next = if on { now.with(one) } else { now.without(one) };
                view.write(Field::Rights, next.bits().to_string(), cx);
            });
        }
    }
}

fn name_of(person: &Person) -> String {
    let nickname = person.member.as_ref().and_then(|one| one.nickname.clone());
    let name = nickname.or(person.name.clone());
    name.unwrap_or("Former member".into())
}

fn standing(member: &MemberView, roles: &[Role], now: i64) -> String {
    let mut words = vec![];
    if member.owner {
        words.push("Owner".to_owned());
    }
    if member.bot {
        words.push("Bot".to_owned());
    }
    let held = roles.iter().filter(|role| member.roles.contains(&role.id));
    words.extend(held.map(|role| role.name.clone()));
    if let Some(until) = member.timeout_until.filter(|until| *until > now) {
        words.push(format!("in a timeout until {}", moment(until)));
    }
    if words.is_empty() {
        words.push("No role".to_owned());
    }
    words.join(", ")
}

pub fn people(view: &mut View, form: &mut Form) {
    form.own(view, "search", "Find someone", None);
    let page = Page::People;
    let filter = view.filter(&page, form.cx);
    let question = filter.directory();
    let Some(people) = form.list(view, &question) else {
        return;
    };
    let (roles, now) = (all_roles(view, form), view.server_time(form.cx));
    if people.is_empty() {
        form.status("none", "Nobody has a name like that.", false);
    }
    for person in &people {
        let member = person.member.as_ref();
        let detail = member.map(|member| standing(member, &roles, now));
        let to = Page::Person(person.user.clone());
        let detail = detail.unwrap_or_default();
        let face = form.face(view, &person.user, 9);
        form.link_with(face, person.user.as_str(), name_of(person), detail, to);
    }
    form.more(view, &question);
}

/// Something about one person, after a question.
fn asked(
    id: &str,
    words: &'static str,
    can: May,
    question: String,
    detail: impl Into<String>,
    act: impl Fn(&mut View, &mut gpui::Context<View>) + Clone + 'static,
) -> Button {
    let detail = detail.into();
    button(id, words, can, move |view, w, cx| {
        let act = act.clone();
        let act: Act = Rc::new(move |view, _, cx| act(view, cx));
        view.ask(&question, &detail, words, act, w, cx);
    })
}

pub fn person(view: &mut View, id: &Id, form: &mut Form) {
    let question = GetProfile { user: id.clone() };
    let Some(profile) = form.answer(view, &question) else {
        return;
    };
    let name = name_of(&profile.person);
    form.section("Who it is");
    form.whose(view, id, name.clone());
    if let Some(bio) = &profile.bio {
        form.text(bio.clone());
    }
    let Some(member) = profile.person.member.clone() else {
        form.muted("They aren’t in this workspace.");
        return;
    };
    let roles = all_roles(view, form);
    let now = view.server_time(form.cx);
    form.muted(standing(&member, &roles, now));
    form.muted(format!("Joined {}", moment(member.joined_at)));
    let names = may(view, form.cx, |rights| rights.name(&member));
    form.line(view, Field::Name, "Nickname in this workspace", names);
    form.save(view);

    if !member.bot {
        form.section("Roles");
        for role in roles.iter().filter(|role| role.id.as_str() != EVERYONE) {
            let has = member.roles.contains(&role.id);
            let can = may(view, form.cx, |rights| rights.assign(&member, role, !has));
            let (user, role_id) = (id.clone(), role.id.clone());
            let key = format!("role.{}", role.id);
            form.switch(
                &key,
                role.name.clone(),
                "",
                has,
                can,
                move |view, on, cx| {
                    let (user, role) = (user.clone(), role_id.clone());
                    if on {
                        change(view, AssignRole { user, role }, cx);
                    } else {
                        change(view, UnassignRole { user, role }, cx);
                    }
                },
            );
        }
    }
    moderation(view, form, &member, &name, now);
    owners(view, form, &member, &name);
    explained(view, form, id);
}

fn moderation(view: &mut View, form: &mut Form, member: &MemberView, name: &str, now: i64) {
    let can = |permission| may(view, form.cx, |rights| rights.moderate(permission, member));
    let (times_out, kicks, bans) = (
        can(Permission::Timeout),
        can(Permission::Kick),
        can(Permission::Ban),
    );
    // Whoever can do none of it doesn't need to read about it.
    if [times_out, kicks, bans]
        .iter()
        .all(|can| matches!(can, Err(Why::Needs(_) | Why::Yourself)))
    {
        return;
    }
    form.section("Moderation");
    let user = member.user.clone();
    let time_out = |duration_ms| TimeOut {
        user: user.clone(),
        duration_ms,
    };
    let rests = member.timeout_until.is_some_and(|until| until > now);
    let mut buttons = vec![];
    if rests {
        let command = time_out(None);
        buttons.push(button(
            "timeout.end",
            "End the timeout",
            times_out,
            move |view, _, cx| {
                change(view, command.clone(), cx);
            },
        ));
    } else {
        for (words, time) in TIMEOUTS {
            let command = time_out(Some(time));
            buttons.push(button(
                format!("timeout.{time}"),
                words,
                times_out,
                move |view, _, cx| {
                    change(view, command.clone(), cx);
                },
            ));
        }
    }
    form.row(
        "timeout",
        "Timeout",
        "They can read, and do nothing else.",
        buttons,
    );

    let kicked = user.clone();
    let kick = asked(
        "kick",
        "Remove",
        kicks,
        format!("Remove {name} from the workspace?"),
        format!(
            "They lose access at once, and can come back with a new invite. {}",
            words::THEIRS_STOPS
        ),
        move |view, cx| {
            let user = kicked.clone();
            change(view, Kick { user }, cx);
        },
    );
    form.row("kick", "Remove from the workspace", "", vec![kick]);

    // Nothing is chosen for them, because the longest one is for good.
    let long = view.picked("ban").and_then(|words| {
        let mut all = BANS.into_iter();
        all.find(|(own, _)| *own == words)
    });
    if bans.is_ok() {
        form.own(
            view,
            "reason",
            "Reason for a ban, if you want to give one",
            None,
        );
        form.choice(
            "ban.long",
            "How long a ban lasts",
            &BANS.map(|(words, _)| (words, words)),
            long.map_or("", |(words, _)| words),
            Ok(()),
            |view, value, cx| {
                view.pick("ban", value.to_owned(), cx);
            },
        );
    }
    let detail = match long {
        Some((words, _)) => format!("How long: {}.", words.to_lowercase()),
        None if bans.is_ok() => "Choose first how long.".to_owned(),
        None => String::new(),
    };
    let mut buttons = vec![];
    // Without the right the button is there with the reason.
    let long = long.or(bans.is_err().then_some(BANS[0]));
    if let Some((words, time)) = long {
        buttons.push(asked(
            "ban",
            "Ban",
            bans,
            format!("Ban {name}? {words}."),
            format!(
                "They lose access at once, and no invite lets them back in meanwhile. {}",
                words::THEIRS_STOPS
            ),
            move |view, cx| {
                let reason = view.value("reason", cx).trim().to_owned();
                let command = BanUser {
                    user: user.clone(),
                    reason: (!reason.is_empty()).then_some(reason),
                    duration_ms: time,
                };
                change(view, command, cx);
            },
        ));
    }
    form.row("ban", "Ban", detail, buttons);
}

fn owners(view: &mut View, form: &mut Form, member: &MemberView, name: &str) {
    let can = about(view, form.cx, |account, rights| {
        let workspace = account.lists.workspace();
        let count = workspace.map_or(0, |workspace| workspace.owners.len());
        rights.owns().ok()?;
        Some((rights.promote(member), rights.demote(member, count)))
    });
    let Ok(Some((promote, demote))) = can else {
        return;
    };
    form.section("Owners");
    let user = member.user.clone();
    if member.owner {
        let act = asked(
            "demote",
            "Make a member",
            demote,
            format!("Should {name} no longer be an owner?"),
            "They keep their roles, and lose everything else that owners can do.",
            move |view, cx| {
                let user = user.clone();
                change(view, Demote { user }, cx);
            },
        );
        form.row(
            "owner",
            "Owner",
            "Owners can do everything here.",
            vec![act],
        );
        return;
    }
    let act = asked(
        "promote",
        "Make an owner",
        promote,
        format!("Make {name} an owner?"),
        "Owners can do everything, also to you.",
        move |view, cx| {
            let user = user.clone();
            change(view, Promote { user }, cx);
        },
    );
    form.row(
        "owner",
        "Not an owner",
        "Owners can do everything here.",
        vec![act],
    );
    if member.bot {
        return;
    }
    let user = member.user.clone();
    let act = asked(
        "recover",
        "Remove second factor",
        Ok(()),
        format!("Remove the second factor of {name}?"),
        "Do this only if you are sure who asked you. All of their devices are signed out.",
        move |view, cx| {
            let user = user.clone();
            change(view, RecoverFactor { user }, cx);
        },
    );
    let words = "They lost their second factor";
    form.row(
        "recover",
        words,
        "Then their password is enough again.",
        vec![act],
    );
}

/// What this person may do, and from where.
fn explained(view: &mut View, form: &mut Form, id: &Id) {
    let own = about(view, form.cx, |account, rights| {
        account.kept.user == *id || rights.sees(Permission::ManageRoles).is_ok()
    });
    if own != Ok(true) {
        return;
    }
    let question = Explain {
        user: Some(id.clone()),
        scope: Scope::Workspace,
    };
    form.section("What they may do");
    let Some(found) = form.answer(view, &question) else {
        return;
    };
    let shown = view.picked("rights").is_some();
    let count = found.decisions.iter().filter(|one| one.allowed).count();
    let toggle = button(
        "rights",
        if shown { "Hide" } else { "Show" },
        Ok(()),
        move |view, _, cx| {
            if shown {
                view.unpick("rights", cx);
            } else {
                view.pick("rights", "all".into(), cx);
            }
        },
    );
    form.row(
        "rights",
        format!("{count} rights"),
        "And where each comes from",
        vec![toggle],
    );
    if !shown {
        return;
    }
    for (_, rights) in words::RIGHTS {
        for (permission, words) in rights {
            let mut all = found.decisions.iter();
            let Some(one) = all.find(|one| one.permission == *permission) else {
                continue;
            };
            let because = about(view, form.cx, |account, _| {
                words::because(one, &account.lists)
            });
            let because = because.unwrap_or_default();
            let answer = if one.allowed { "Yes" } else { "No" };
            let row = format!("because.{permission:?}");
            form.row(&row, *words, format!("{answer}. {because}"), vec![]);
        }
    }
}

const EXPIRES: [(&str, &str); 5] = [
    ("day", "After a day"),
    ("week", "After a week"),
    ("month", "After 30 days"),
    ("date", "After a day that you choose"),
    ("never", "Never"),
];
const SHOWN: [(&str, &str); 3] = [("active", "Active"), ("ended", "Ended"), ("all", "All")];
const INVITES: [(&str, &str); 3] = [
    ("link", "A link"),
    ("email", "A mail to one address"),
    ("code", "A code to type"),
];

pub fn invites(view: &mut View, form: &mut Form) {
    let makes = may(view, form.cx, |rights| {
        rights.may(Permission::CreateInvites)
    });
    let ends = may(view, form.cx, |rights| {
        rights.may(Permission::DeleteInvites)
    });
    revealed(view, form);
    if makes.is_ok() {
        new_invite(view, form);
    } else {
        form.why(makes);
    }

    form.section("Invites");
    let question = Invites { before: None };
    if let Some(invites) = form.list(view, &question) {
        let shown = view.picked("invites.shown").unwrap_or("active").to_owned();
        form.choice(
            "invites.shown",
            "Which ones",
            &SHOWN,
            &shown,
            Ok(()),
            |view, value, cx| {
                view.pick("invites.shown", value.to_owned(), cx);
            },
        );
        let fits = |invite: &&Invite| match &*shown {
            "all" => true,
            "ended" => invite.status != InviteStatus::Active,
            _ => invite.status == InviteStatus::Active,
        };
        let fitting: Vec<&Invite> = invites.iter().filter(fits).collect();
        if invites.is_empty() {
            form.muted("Nobody has made one yet.");
        } else if fitting.is_empty() {
            // Older ones can be further down in the list.
            form.muted("None of those that are loaded here.");
        }
        for invite in fitting {
            row_of(view, form, invite, ends);
        }
        form.more(view, &question);
    }

    form.section("Addresses that need no invite");
    if let Some(list) = form.answer(view, &Allowlist {}) {
        if list.is_empty() {
            form.muted("None.");
        }
        for one in list {
            let entry = one.id.clone();
            let remove = button(
                format!("allowed.{entry}"),
                "Remove",
                ends,
                move |view, _, cx| {
                    let entry = entry.clone();
                    change(view, DisallowAddress { entry }, cx);
                },
            );
            let by = called(view, &one.added_by, form.cx);
            let mut detail = vec![format!("Added by {by}, {}", moment(one.added_at))];
            detail.extend(one.note);
            form.row(
                one.id.as_str(),
                one.pattern,
                detail.join(" · "),
                vec![remove],
            );
        }
    }
    if makes.is_ok() {
        let add: Act = Rc::new(|view, w, cx| {
            let pattern = view.take("pattern", w, cx);
            let note = view.take("pattern.note", w, cx);
            let note = Some(note).filter(|note| !note.trim().is_empty());
            change(view, AllowAddress { pattern, note }, cx);
        });
        let label = "Address, or a domain such as @example.com";
        form.own(view, "pattern", label, Some(add.clone()));
        let label = "Why it is here, for others who manage invites";
        form.own(view, "pattern.note", label, Some(add.clone()));
        form.main("allow", "Add", true, add);
    }
}

fn new_invite(view: &mut View, form: &mut Form) {
    form.section("New invite");
    let kind = view.picked("invite").unwrap_or("link").to_owned();
    form.choice(
        "invite",
        "Kind",
        &INVITES,
        &kind,
        Ok(()),
        |view, value, cx| {
            view.pick("invite", value.to_owned(), cx);
        },
    );
    let expires = view.picked("expires").unwrap_or("week").to_owned();
    form.choice(
        "expires",
        "Stops working",
        &EXPIRES,
        &expires,
        Ok(()),
        |view, value, cx| {
            view.pick("expires", value.to_owned(), cx);
        },
    );
    let by_date = expires == "date";
    let make: Act = Rc::new(|view, _, cx| {
        let kind = match view.picked("invite") {
            Some("email") => InviteKind::Email,
            Some("code") => InviteKind::Code,
            _ => InviteKind::Link,
        };
        let code = view.value("code", cx);
        if kind == InviteKind::Code
            && let Some(problem) = bad_code(&code)
        {
            return view.say(problem, cx);
        }
        // A mail works once, whatever was typed before for something else.
        let max_uses = match uses(&view.value("uses", cx)) {
            _ if kind == InviteKind::Email => None,
            Ok(uses) => uses,
            Err(problem) => return view.say(problem, cx),
        };
        let now = view.server_time(cx);
        let last = day(&view.value("last-day", cx), true);
        if view.picked("expires") == Some("date") {
            match last {
                None => return view.say("Write the last day like 2026-12-28.", cx),
                Some(end) if end <= now => return view.say("That day is over already.", cx),
                Some(_) => {}
            }
        }
        let text = |key: &str| Some(view.value(key, cx)).filter(|text| !text.trim().is_empty());
        let new = NewInvite {
            kind,
            code: Some(code),
            max_uses,
            expires: match view.picked("expires") {
                Some("day") => Expiry::At(now + DAY),
                Some("month") => Expiry::At(now + 30 * DAY),
                Some("date") => last.map_or(Expiry::Week, Expiry::At),
                Some("never") => Expiry::Never,
                _ => Expiry::Week,
            },
            email: text("email"),
            note: text("note"),
        };
        view.drive(cx, |settings, accounts, now| {
            settings.invite(accounts, new, now)
        });
    });
    if by_date {
        let label = "The last day that it works, such as 2026-12-28";
        form.own(view, "last-day", label, Some(make.clone()));
    }
    if kind == "code" {
        form.own(
            view,
            "code",
            "Code, 6 to 32 letters and digits",
            Some(make.clone()),
        );
    }
    let label = if kind == "email" {
        "Address that gets the mail"
    } else {
        "Only for this address, if you want"
    };
    form.own(view, "email", label, Some(make.clone()));
    if kind != "email" {
        form.own(
            view,
            "uses",
            "How often it works, 0 without a limit",
            Some(make.clone()),
        );
    }
    form.own(
        view,
        "note",
        "Note for others who manage invites",
        Some(make.clone()),
    );
    form.main("invite.make", "Make the invite", true, make);
}

fn row_of(view: &View, form: &mut Form, invite: &Invite, ends: May) {
    let what = match invite.kind {
        InviteKind::Email => format!("For {}", invite.email.clone().unwrap_or_default()),
        InviteKind::Link => format!("Link ending in {}", invite.hint),
        InviteKind::Code => format!("Code ending in {}", invite.hint),
    };
    let by = called(view, &invite.created_by, form.cx);
    let mut detail = vec![words::invite(invite.status).to_owned(), format!("by {by}")];
    detail.push(match invite.max_uses {
        0 => format!("used {} times", invite.uses),
        most => format!("used {} of {most} times", invite.uses),
    });
    if let Some(at) = invite.expires_at {
        detail.push(format!("until {}", moment(at)));
    }
    if let Some(note) = &invite.note {
        detail.push(note.clone());
    }
    detail.extend(words::invite_mail(invite));
    let came: Vec<String> = invite
        .redemptions
        .iter()
        .map(|one| called(view, &one.user, form.cx))
        .collect();
    if !came.is_empty() {
        detail.push(format!("used by {}", came.join(", ")));
    }
    let id = invite.id.clone();
    let act = if invite.status == InviteStatus::Active {
        button(
            format!("revoke.{id}"),
            "Revoke",
            ends,
            move |view, _, cx| {
                let invite = id.clone();
                change(view, RevokeInvite { invite }, cx);
            },
        )
    } else {
        button(
            format!("delete.{id}"),
            "Delete",
            ends,
            move |view, _, cx| {
                let invite = id.clone();
                change(view, DeleteInvite { invite }, cx);
            },
        )
    };
    form.row(invite.id.as_str(), what, detail.join(" · "), vec![act]);
}

pub fn bans(view: &mut View, form: &mut Form) {
    let can = may(view, form.cx, |rights| rights.may(Permission::Ban));
    let question = Bans { before: None };
    let Some(bans) = form.list(view, &question) else {
        return;
    };
    if bans.is_empty() {
        form.muted("Nobody is banned.");
    }
    for ban in &bans {
        let name = if ban.deleted {
            words::DELETED_ACCOUNT.to_owned()
        } else {
            called(view, &ban.user, form.cx)
        };
        let mut detail = vec![format!("Since {}", moment(ban.at))];
        detail.push(match ban.expires_at {
            Some(at) => format!("until {}", moment(at)),
            None => "for good".into(),
        });
        if let Some(actor) = &ban.actor {
            detail.push(format!("by {}", called(view, actor, form.cx)));
        }
        if let Some(reason) = &ban.reason {
            detail.push(reason.clone());
        }
        let user = ban.user.clone();
        let lift = button(
            format!("unban.{user}"),
            "Lift the ban",
            can,
            move |view, _, cx| {
                let user = user.clone();
                change(view, Unban { user }, cx);
            },
        );
        form.person(view, &ban.user, name, detail.join(" · "), vec![lift]);
    }
    form.more(view, &question);
}

/// Says the names as they are now.
struct Names<'a>(&'a Lists);

impl Speaker for Names<'_> {
    fn name(&self, kind: audit::Kind, id: &Id) -> Option<String> {
        let Self(lists) = self;
        match kind {
            audit::Kind::Person => lists.name_of(id).map(str::to_owned),
            audit::Kind::Role => {
                let role = lists.roles().iter().find(|role| role.id == *id)?;
                Some(role.name.clone())
            }
            audit::Kind::Channel => lists.channel(id).map(|channel| lists.title(channel)),
            audit::Kind::Category => {
                let mut all = lists.categories().iter();
                Some(all.find(|category| category.id == *id)?.name.clone())
            }
        }
    }

    fn time(&self, at: i64) -> String {
        moment(at)
    }
}

pub fn audit(view: &mut View, form: &mut Form) {
    let page = Page::Audit;
    let filter = view.filter(&page, form.cx);
    let action = filter.action.clone().unwrap_or_default();
    form.choice(
        "group",
        "What",
        &audit::GROUPS.map(|(words, group)| (group, words)),
        &action,
        Ok(()),
        |view, value, cx| {
            let mut filter = view.filter(&Page::Audit, cx);
            filter.action = (!value.is_empty()).then(|| value.to_owned());
            view.choose(filter, cx);
        },
    );
    let days: Act = Rc::new(|view, _, cx| {
        let mut filter = view.filter(&Page::Audit, cx);
        filter.from = day(&view.value("from", cx), false);
        filter.until = day(&view.value("until", cx), true);
        view.choose(filter, cx);
    });
    form.own(
        view,
        "from",
        "From the day, such as 2026-12-01",
        Some(days.clone()),
    );
    form.own(view, "until", "Up to the day", Some(days.clone()));
    form.main("days", "Show these days", true, days);
    match &filter.actor {
        Some(actor) => {
            let words = format!("Only by {}. Show everyone", called(view, actor, form.cx));
            form.button("actor.any", words, Kind::Other, |view, _, cx| {
                let mut filter = view.filter(&Page::Audit, cx);
                filter.actor = None;
                view.choose(filter, cx);
            });
        }
        None => super::workspace::choose_person(
            view,
            form,
            ("actor", "Only by this person"),
            &[],
            Ok(()),
            |view, id, cx| {
                let filter = Filter {
                    actor: Some(id),
                    ..view.filter(&Page::Audit, cx)
                };
                view.choose(filter, cx);
            },
        ),
    }
    form.button("refresh", "Look again", Kind::Other, |view, _, cx| {
        view.refresh(cx)
    });

    form.section("Entries");
    let question = filter.audit();
    let Some(entries) = form.list(view, &question) else {
        return;
    };
    if entries.is_empty() {
        form.muted("Nothing like that is in the log.");
    }
    for entry in &entries {
        let by = match &entry.actor {
            Some(actor) => called(view, actor, form.cx),
            None => "The server".into(),
        };
        let known = about(view, form.cx, |account, _| {
            let names = Names(&account.lists);
            (audit::about(entry, &names), audit::details(entry, &names))
        });
        let (target, lines) = known.unwrap_or_default();
        let mut detail = vec![moment(entry.at)];
        // Whatever has no name any more is still told apart by its ID.
        detail.extend(target.or(entry.target.clone()));
        detail.extend(lines);
        let words = format!("{by}: {}", words::action(&entry.action));
        form.row(&entry.id, words, detail.join(" · "), vec![]);
    }
    form.more(view, &question);
}
