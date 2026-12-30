//! The workspace: rights, roles, channels and members.

use aulora_api::{
    Id,
    access::{
        Addon, Audit, BanUser, GetOverrides, GetSettings, Invites, Kick, Me, MemberView, Role,
        Scope, Staying, UpdateSettings,
    },
    connections::{Service, Setup, SetupLevel},
};

use super::*;

fn settings(domains: &[&str]) -> Value {
    json!({
        "signupEnabled": true, "inviteOnly": true, "allowedEmailDomains": domains,
        "voiceEnabled": true, "videoEnabled": true, "screenShareEnabled": true,
        "maxCallParticipants": 10, "auditDays": 180, "addons": [],
    })
}

fn invite(name: &str, at: i64) -> Value {
    json!({
        "id": name, "kind": "link", "status": "active", "createdBy": "theo", "createdAt": at,
        "note": null, "hint": "cdef", "email": null, "mail": null, "maxUses": 0, "uses": 0,
        "expiresAt": null, "redemptions": [],
    })
}

fn a_member(user: &str, owner: bool, roles: &[&str]) -> MemberView {
    MemberView {
        user: id(user),
        owner,
        bot: false,
        nickname: None,
        roles: roles.iter().map(|role| id(role)).collect(),
        joined_at: 0,
        timeout_until: None,
    }
}

fn at<'a>(me: &'a Me, roles: &'a [Role], now: i64) -> Rights<'a> {
    Rights { me, roles, now }
}

#[test]
fn rank_and_rights_decide_and_the_reason_is_told() {
    use Permission as P;
    let of =
        |name, position, list| serde_json::from_value::<Role>(role(name, position, list)).unwrap();
    let roles = [
        of("high", 3, &[P::Ban]),
        of("mid", 2, &[P::Kick]),
        of("low", 1, &[P::Kick, P::Speak]),
        of("everyone", 0, &[]),
    ];
    let mut me = Me {
        user: id("mira"),
        owner: false,
        nickname: None,
        roles: vec![id("mid")],
        timeout_until: Some(100),
        permissions: Permissions::of(&[P::Kick, P::ManageRoles]),
        sections: vec![],
    };
    let (theo, boss) = (a_member("theo", false, &["low"]), a_member("o", true, &[]));
    let equal = a_member("sam", false, &["mid"]);
    let mira = a_member("mira", false, &["mid"]);
    let now = at(&me, &roles, 100);
    assert_eq!(now.moderate(P::Kick, &theo), Ok(()));
    assert_eq!(now.moderate(P::Ban, &theo), Err(Why::Needs(P::Ban)));
    assert_eq!(now.moderate(P::Kick, &equal), Err(Why::TheirRank));
    assert_eq!(now.moderate(P::Kick, &boss), Err(Why::TheirRank));
    assert_eq!(now.moderate(P::Kick, &mira), Err(Why::Yourself));
    assert_eq!(
        at(&me, &roles, 99).moderate(P::Kick, &theo),
        Err(Why::Timeout(100))
    );
    // They still see everything in a timeout.
    assert_eq!(at(&me, &roles, 99).sees(P::Kick), Ok(()));

    assert_eq!(now.role(&roles[2]), Ok(()));
    assert_eq!(now.role(&roles[1]), Err(Why::RoleRank));
    assert_eq!(now.role_rights(&roles[3]), Err(Why::OwnersOnly));
    assert_eq!(now.delete_role(&roles[3]), Err(Why::Everyone));
    // It would also let Theo speak, which Mira can't give. Taking it away gives nothing.
    assert_eq!(now.assign(&theo, &roles[2], true), Err(Why::NotYours));
    assert_eq!(now.assign(&theo, &roles[2], false), Ok(()));
    assert_eq!(now.promote(&theo), Err(Why::OwnersOnly));

    me.owner = true;
    me.permissions = Permissions::ALL;
    let owner = at(&me, &roles, 100);
    assert_eq!(owner.assign(&mira, &roles[0], true), Ok(()));
    assert_eq!(owner.promote(&boss), Err(Why::IsOwner));
    assert_eq!(owner.demote(&boss, 1), Err(Why::LastOwner));
    assert_eq!(owner.demote(&boss, 2), Ok(()));
    assert_eq!(
        owner.give(Permissions::of(&[P::ManageEmoji])),
        Err(Why::Retired)
    );
    assert_eq!(owner.give_bot(P::ManageRoles), Err(Why::BotNever));
    assert!(Why::Needs(P::Ban).message().contains("Ban people"));
}

#[test]
fn a_page_that_someone_may_not_see_asks_for_nothing() {
    let mut app = App::member(false, &[Permission::Ban]);
    for page in [Page::Workspace, Page::Overview, Page::Bots] {
        app.open(&page);
        let now = app.now();
        assert!(app.settings.sees(app.account(), &page, now).is_err());
    }
    assert_eq!(app.count("access.settings"), 0);
    assert_eq!(app.count("administration.overview"), 0);
    assert!(!app.streams.iter().any(|stream| stream == "bots"));
    assert!(app.says.is_empty());
}

#[test]
fn a_refusal_stays_on_the_page_with_its_reason() {
    let mut app = App::member(false, &[Permission::Ban]);
    app.server
        .insert("access.bans", json!({"items": [], "next": null}));
    app.open(&Page::Bans);
    let ban = |app: &mut App| {
        app.call(|settings, accounts, now| {
            let command = BanUser {
                user: id("theo"),
                reason: None,
                duration_ms: None,
            };
            settings.change(accounts, &Page::Bans, command, now)
        });
    };
    ban(&mut app);
    // A second click is the same ban.
    ban(&mut app);
    assert_eq!(app.count("access.ban"), 1);
    assert!(app.settings.is_busy(&Page::Bans));
    let asked = app.count("access.bans");
    app.fail("access.ban", Code::Denied);
    assert!(!app.settings.is_busy(&Page::Bans));
    assert_eq!(app.settings.problem(&Page::Bans), Some("Not like this."));
    assert!(matches!(&app.says[..], [Say::Tell { .. }]));
    // What is shown was wrong about something, so it is asked for again.
    assert_eq!(app.count("access.bans"), asked + 1);
    ban(&mut app);
    assert_eq!(app.settings.problem(&Page::Bans), None);
}

#[test]
fn what_the_server_cant_answer_is_asked_again_and_a_late_answer_doesnt_count() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.open(&Page::Workspace);
    assert_eq!(app.count("access.settings"), 1);
    app.refuse("access.settings", Code::Unavailable);
    let seen = |app: &App| {
        let seen = app.settings.answer(&GetSettings {});
        (seen.value.is_some(), seen.problem.is_some())
    };
    assert_eq!(seen(&app), (false, true));
    assert_eq!(app.count("access.settings"), 1);
    app.pass(5_000);
    assert_eq!(app.count("access.settings"), 2);

    // Something changes while the answer is on its way, so that one is out of date already.
    app.event("workspace", "workspace", app.workspace["workspace"].clone());
    app.reply("access.settings", 200, &settings(&["old.example"]));
    assert_eq!(app.count("access.settings"), 3);
    app.reply("access.settings", 200, &settings(&["new.example"]));
    assert_eq!(seen(&app), (true, false));
    let domains = app.field(&Page::Workspace, &Field::Domains);
    assert_eq!(domains.text, "new.example");
}

#[test]
fn two_windows_share_what_is_typed_until_it_is_saved() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    let page = Page::Workspace;
    app.open(&page);
    app.open(&page);
    assert_eq!(app.count("access.settings"), 1);
    app.write(&page, Field::Name, "Ridge");
    app.close(&page);
    let name = app.field(&page, &Field::Name);
    assert_eq!((name.text.as_str(), name.changed), ("Ridge", true));

    app.save(&page);
    assert!(app.settings.is_saving(&page, &Field::Name));
    let (_, args) = app.last("access.update_workspace");
    assert_eq!(args["name"], "Ridge");
    assert!(args["beforeName"].is_string());
    assert_eq!(args["description"], Value::Null);
    assert_eq!(args["beforeDescription"], Value::Null);
    app.done("access.update_workspace", Value::Null);
    assert!(!app.settings.is_changed(&page));
    assert_eq!(app.field(&page, &Field::Name).text, "Ridge");
    // The server made something else of it.
    app.workspace["workspace"]["name"] = "Ridge Ltd".into();
    app.event("workspace", "workspace", app.workspace["workspace"].clone());
    let name = app.field(&page, &Field::Name);
    assert_eq!((name.text.as_str(), name.changed), ("Ridge Ltd", false));
}

/// What they save is about to be what the server has, so the text from before it is a change.
#[test]
fn going_back_to_the_old_text_while_it_is_saved_is_a_change_too() {
    let page = Page::Workspace;
    let backs: [fn(&mut App, &str); 3] = [
        |app, old| app.write(&Page::Workspace, Field::Name, old),
        |app, _| app.settings.undo(&Page::Workspace, &Field::Name),
        |app, _| app.settings.undo_all(&Page::Workspace),
    ];
    for back in backs {
        let mut app = App::member(false, &[Permission::ManageWorkspace]);
        app.server.insert("access.settings", settings(&[]));
        app.open(&page);
        let old = app.field(&page, &Field::Name).text;
        app.write(&page, Field::Name, "Ridge");
        app.save(&page);
        back(&mut app, &old);
        // Something else about the workspace comes first.
        app.event("workspace", "workspace", app.workspace["workspace"].clone());
        app.workspace["workspace"]["name"] = "Ridge".into();
        app.event("workspace", "workspace", app.workspace["workspace"].clone());
        app.done("access.update_workspace", Value::Null);
        let name = app.field(&page, &Field::Name);
        assert_eq!((name.text.as_str(), name.changed), (old.as_str(), true));
        assert_eq!(name.meanwhile, None);
        app.save(&page);
        let (_, args) = app.last("access.update_workspace");
        assert_eq!(args["name"], old.as_str());
        assert_eq!(args["beforeName"], "Ridge");
    }
}

/// The server took nothing, so the old text is no change.
#[test]
fn going_back_from_a_text_that_is_refused_leaves_nothing_to_save() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    let page = Page::Workspace;
    app.open(&page);
    let old = app.field(&page, &Field::Name).text;
    app.write(&page, Field::Name, "Ridge");
    app.save(&page);
    app.write(&page, Field::Name, &old);
    app.fail("access.update_workspace", Code::Invalid);
    assert!(!app.settings.is_changed(&page));
}

#[test]
fn somebody_elses_words_are_never_overwritten_unseen() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    let page = Page::Workspace;
    app.open(&page);
    app.write(&page, Field::Name, "Mine");
    app.workspace["workspace"]["name"] = "Theirs".into();
    app.event("workspace", "workspace", app.workspace["workspace"].clone());
    let name = app.field(&page, &Field::Name);
    assert_eq!(name.text, "Mine");
    assert_eq!(name.meanwhile.as_deref(), Some("Theirs"));
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 0);
    assert!(app.settings.problem(&page).unwrap().contains("Somebody"));

    let account = app.accounts.account(app.number).unwrap();
    app.settings.insist(account, &page, &Field::Name);
    assert_eq!(app.field(&page, &Field::Name).meanwhile, None);
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 1);

    // Or theirs after all.
    app.settings.undo(&page, &Field::Name);
    assert_eq!(app.field(&page, &Field::Name).text, "Theirs");
}

#[test]
fn two_people_can_change_different_rights_of_a_role() {
    use Permission as P;
    let mut app = App::owner();
    let page = Page::Role(id("guest"));
    app.open(&page);
    let bits = |list: &[P]| Permissions::of(list).bits().to_string();
    app.write(&page, Field::Rights, &bits(&[P::Speak]));
    app.workspace["roles"][2]["permissions"] = rights(&[P::Connect]);
    app.event("workspace", "roles", app.workspace["roles"].clone());
    assert_eq!(app.field(&page, &Field::Rights).meanwhile, None);
    app.save(&page);
    let (_, args) = app.last("access.set_role_permissions");
    assert_eq!(args["permissions"], rights(&[P::Speak, P::Connect]));
    assert_eq!(args["before"], rights(&[P::Connect]));
}

#[test]
fn a_change_in_a_channel_leaves_every_other_override_alone() {
    use Permission as P;
    let mut app = App::new();
    let mut channel = fixtures::channel("c", "text", 0);
    channel["permissions"] = rights(&[P::ManageChannels]);
    app.workspace = fixtures::workspace(&[], &[channel]);
    app.welcome();
    app.belongs();
    let theo = json!({"target": {"type": "member", "id": "theo"},
        "allow": rights(&[P::Speak]), "deny": "0"});
    let guest = json!({"target": {"type": "role", "id": "guest"},
        "allow": "0", "deny": rights(&[P::Connect])});
    app.server.insert("access.overrides", json!([theo, guest]));
    let page = Page::Channel(id("c"));
    app.open(&page);
    let field = Field::ForRole(id("guest"));
    let grants = Grants::parse(&app.field(&page, &field).text).unwrap();
    assert!(grants.deny.has(P::Connect));

    app.write(&page, field, &Grants::default().text());
    app.write(&page, Field::About, "All about it");
    app.save(&page);
    let (_, args) = app.last("access.set_overrides");
    assert_eq!(args["scope"], json!({"type": "channel", "id": "c"}));
    assert_eq!(args["overrides"], json!([theo]));
    assert_eq!(args["before"], json!([theo, guest]));
    assert_eq!(app.last("access.update_channel").1["topic"], "All about it");
    assert_eq!(app.count("access.set_overrides"), 1);
    let scope = Scope::Channel(id("c"));
    let known = app.settings.answer(&GetOverrides { scope });
    assert_eq!(known.value.map(Vec::len), Some(2));
}

#[test]
fn settings_that_are_made_later_know_the_connection() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    // Nobody tells them again that there is a connection, or who Mira is.
    app.settings = Settings::new(app.number);
    let page = Page::Workspace;
    app.open(&page);
    assert!(app.settings.is_online());
    let seen = app.settings.answer(&GetSettings {});
    assert!(seen.value.is_some() && !seen.old);
    app.write(&page, Field::Name, "Ridge");
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 1);
}

#[test]
fn offline_nothing_leaves_and_everything_stays() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server
        .insert("access.settings", settings(&["a.example"]));
    let page = Page::Workspace;
    app.open(&page);
    app.write(&page, Field::Name, "Ridge");
    app.cut();
    let seen = app.settings.answer(&GetSettings {});
    assert!(seen.old && seen.value.is_some() && seen.at.is_some());
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 0);
    assert!(app.settings.problem(&page).unwrap().contains("offline"));
    assert!(app.settings.is_changed(&page));

    let asked = app.count("access.settings");
    app.reconnect();
    assert!(app.count("access.settings") > asked);
    assert!(!app.settings.answer(&GetSettings {}).old);
    assert_eq!(app.count("access.update_workspace"), 0);
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 1);
}

#[test]
fn after_a_restart_the_words_are_there_unless_they_were_saved() {
    let page = Page::Workspace;
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    app.open(&page);
    app.write(&page, Field::Name, "Ridge");
    app.write(&page, Field::About, "A hill");
    app.save(&page);
    let kept = app.settings.keep(&page).unwrap();

    // The app ended before the answer. The name had got through, and the text hadn't.
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    app.settings.restore(&page, &kept);
    app.open(&page);
    assert!(app.field(&page, &Field::Name).changed);
    app.workspace["workspace"]["name"] = "Ridge".into();
    app.event("workspace", "workspace", app.workspace["workspace"].clone());
    assert_eq!(app.settings.changed(&page), [Field::About]);
    assert_eq!(app.field(&page, &Field::About).text, "A hill");
    app.settings.restore(&page, "not something this app wrote");
}

/// The device couldn't read what was left, because it was offline for too long.
#[test]
fn words_that_come_back_late_stand_beside_the_new_ones() {
    let page = Page::Workspace;
    let app = || {
        let mut app = App::member(false, &[Permission::ManageWorkspace]);
        app.server.insert("access.settings", settings(&[]));
        app.open(&page);
        app
    };
    let mut before = app();
    before.write(&page, Field::Name, "Ridge");
    before.write(&page, Field::About, "A hill");
    let kept = before.settings.keep(&page).unwrap();

    let mut app = app();
    app.write(&page, Field::Name, "Harbour");
    app.write(&page, Field::About, "By the sea");
    app.settings.restore(&page, &kept);
    let about = app.field(&page, &Field::About);
    assert!(about.text.contains("A hill") && about.text.contains("By the sea"));
    assert_eq!(about.meanwhile, None);
    // A name is one value, and they have just given another one.
    assert_eq!(app.field(&page, &Field::Name).text, "Harbour");
}

#[test]
fn when_the_right_is_gone_the_page_empties_and_hands_back_the_words() {
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    let page = Page::Workspace;
    app.open(&page);
    app.write(&page, Field::Name, "Ridge");
    app.allowed(&[]);
    let words = vec![Rescued {
        page: page.clone(),
        field: Field::Name,
        text: "Ridge".into(),
    }];
    let pages = vec![page.clone()];
    assert_eq!(app.says, [Say::Lost { pages, words }]);
    // The answer that was on its way is for nobody any more.
    app.reply("access.settings", 200, &settings(&["a.example"]));
    assert!(app.settings.answer(&GetSettings {}).value.is_none());
    assert!(!app.settings.is_changed(&page));
    app.save(&page);
    assert_eq!(app.count("access.update_workspace"), 0);

    // Said once. And it works again as soon as they may.
    assert_eq!(app.says.len(), 1);
    app.allowed(&[Permission::ManageWorkspace]);
    assert_eq!(app.count("access.settings"), 2);
}

#[test]
fn without_the_workspace_nothing_of_it_stays() {
    let mut app = App::member(false, &[Permission::ManageRoles]);
    let page = Page::Role(id("guest"));
    app.open(&page);
    app.write(&page, Field::Name, "Guests");
    app.close(&page);
    let mut access = app.workspace["access"].clone();
    access["me"] = Value::Null;
    app.event("workspace", "access", access);
    let [Say::Lost { words, .. }] = &app.says[..] else {
        panic!("{:?}", app.says);
    };
    assert_eq!(words[0].text, "Guests");
    let now = app.now();
    assert_eq!(
        app.settings.sees(app.account(), &Page::People, now),
        Err(Why::NotMember)
    );
    assert_eq!(
        app.settings.sees(app.account(), &Page::Profile, now),
        Ok(())
    );
}

#[test]
fn a_list_stays_as_long_as_it_was_when_it_changes() {
    let mut app = App::member(false, &[Permission::CreateInvites]);
    app.server.insert("access.allowlist", json!([]));
    app.open(&Page::Invites);
    let cursor = json!({"at": 2, "id": "i2"});
    let first = json!({"items": [invite("i3", 3), invite("i2", 2)], "next": cursor});
    app.reply("access.invites", 200, &first);
    let question = Invites { before: None };
    let ids = |app: &App| -> Vec<String> {
        let seen = app.settings.list(&question);
        let rows = seen.value.into_iter().flatten();
        rows.map(|one| one.id.to_string()).collect()
    };
    assert!(app.settings.list(&question).more);
    app.call(|settings, accounts, now| settings.more(accounts, &question, now));
    assert!(app.body("access.invites").contains("i2"));
    // A row that moved meanwhile isn't there twice.
    let second = json!({"items": [invite("i2", 2), invite("i1", 1)], "next": null});
    app.reply("access.invites", 200, &second);
    assert_eq!(ids(&app), ["i3", "i2", "i1"]);

    app.event("workspace", "invite", json!({"id": "i4", "invite": null}));
    let first = json!({"items": [invite("i4", 4), invite("i3", 3)], "next": cursor});
    app.reply("access.invites", 200, &first);
    // Still the old one, until the new one is as long.
    assert_eq!(ids(&app), ["i3", "i2", "i1"]);
    app.reply("access.invites", 200, &second);
    assert_eq!(ids(&app), ["i4", "i3", "i2", "i1"]);
}

#[test]
fn a_search_waits_until_someone_stops_typing() {
    let mut app = App::member(false, &[]);
    app.server
        .insert("people.directory", json!({"items": [], "next": null}));
    app.open(&Page::People);
    for name in ["t", "th", "the"] {
        app.call(|settings, accounts, now| settings.search(accounts, &Page::People, name, now));
        app.pass(50);
    }
    assert_eq!(app.count("people.directory"), 1);
    app.pass(250);
    assert_eq!(app.count("people.directory"), 2);
    let question = app.settings.filter(&Page::People).directory();
    assert_eq!(question.search.as_deref(), Some("the"));
    assert!(app.settings.list(&question).value.is_some());
}

#[test]
fn an_invite_is_made_here_and_shown_once() {
    let mut app = App::member(false, &[Permission::CreateInvites]);
    app.open(&Page::Invites);
    let make = |app: &mut App| {
        app.call(|settings, accounts, now| {
            let new = NewInvite {
                kind: aulora_api::access::InviteKind::Link,
                code: None,
                max_uses: None,
                expires: aulora_api::access::Expiry::Week,
                email: Some(" ".into()),
                note: None,
            };
            settings.invite(accounts, new, now)
        });
    };
    make(&mut app);
    make(&mut app);
    assert_eq!(app.count("access.create_invite"), 1);
    let (_, args) = app.last("access.create_invite");
    let code = args["code"].as_str().unwrap().to_owned();
    assert_eq!(code.len(), 48);
    assert_eq!(args["email"], Value::Null);
    assert!(app.settings.revealed(&Page::Invites).is_none());

    app.done("access.create_invite", json!("i1"));
    let shown = app.settings.revealed(&Page::Invites).unwrap();
    assert_eq!(shown.what, Revealed::Invite);
    let link = format!("https://chat.example.org/invite/{code}");
    assert_eq!(shown.texts, [Secret::new(link)]);
    assert!(!format!("{shown:?} {:?}", app.says).contains(&code));
    app.close(&Page::Invites);
    assert!(app.settings.revealed(&Page::Invites).is_none());
}

#[test]
fn what_is_new_gets_its_own_page() {
    let mut app = App::owner();
    app.open(&Page::Roles);
    app.call(|settings, accounts, now| settings.create_role(accounts, "Guides", now));
    app.done("access.create_role", json!("guides"));
    let page = Page::Role(id("guides"));
    assert_eq!(app.says, [Say::Made { page }]);
}

#[test]
fn a_change_without_an_answer_says_that_it_may_have_worked() {
    let mut app = App::owner();
    app.server.insert("access.settings", settings(&[]));
    app.open(&Page::Workspace);
    let change = UpdateSettings {
        invite_only: Some(false),
        ..UNCHANGED
    };
    app.call(|settings, accounts, now| settings.change(accounts, &Page::Workspace, change, now));
    let asked = app.count("access.settings");
    app.fail("access.update_settings", Code::Expired);
    let problem = app.settings.problem(&Page::Workspace).unwrap();
    assert!(problem.contains("may have worked"));
    assert_eq!(app.count("access.settings"), asked + 1);
}

#[test]
fn a_feature_says_why_it_cannot_work_here() {
    let page = Page::Workspace;
    let setup = Setup {
        service: Service::Github,
        level: SetupLevel::Off,
        detail: "No app is registered.".into(),
        source: None,
        missing: vec![],
        callback: String::new(),
        webhook: None,
        manage_url: None,
    };
    let config = json!({
        "apiVersion": 2, "version": "2.0.0", "minClientVersion": "2.0.0",
        "recommendedClientVersion": null, "capabilities": [],
    });
    let mut app = App::owner();
    app.server.insert("access.settings", settings(&[]));
    app.open(&page);
    // Nobody reads a reason that isn't certain.
    assert_eq!(app.settings.equipment().lacks(Addon::Github), None);
    assert_eq!(app.settings.equipment().no_calls(), None);
    let setups = serde_json::to_value([setup]).unwrap();
    app.reply("connections.setup", 200, &setups);
    app.reply("/v2/config", 200, &config);
    let github = app.settings.equipment().lacks(Addon::Github).unwrap();
    assert!(github.contains("No app is registered."), "{github}");
    let calls = app.settings.equipment().lacks(Addon::ScheduledCalls);
    assert!(calls.is_some());
    assert_eq!(app.settings.equipment().lacks(Addon::Notes), None);

    // Only owners may ask what is set up.
    let mut app = App::member(false, &[Permission::ManageWorkspace]);
    app.server.insert("access.settings", settings(&[]));
    app.open(&page);
    assert_eq!(app.count("connections.setup"), 0);
    assert_eq!(app.count("transcripts.settings"), 0);
}

#[test]
fn a_call_has_as_many_people_as_a_server_takes() {
    let mut app = App::owner();
    app.server.insert("access.settings", settings(&[]));
    let page = Page::Workspace;
    app.open(&page);
    app.write(&page, Field::CallLimit, "51");
    app.save(&page);
    assert_eq!(app.count("access.update_settings"), 0);
    assert!(app.settings.problem(&page).unwrap().contains("2 to 50"));
    app.write(&page, Field::CallLimit, " 50 ");
    app.save(&page);
    let (_, args) = app.last("access.update_settings");
    assert_eq!(args["maxCallParticipants"], 50);
}

#[test]
fn everybody_whom_the_log_names_is_asked_for() {
    let entry = json!({
        "id": "e1", "actor": "mira", "action": "channel.member", "target": "general",
        "metadata": {"user": "theo", "count": 1}, "at": 1,
    });
    let entry = serde_json::from_value(entry).unwrap();
    assert_eq!(Audit::people(&entry), [id("mira"), id("theo")]);
}

#[test]
fn another_account_changes_nothing_here() {
    let mut app = App::owner();
    app.open(&Page::Roles);
    let kick = Kick { user: id("theo") };
    app.call(|settings, accounts, now| settings.change(accounts, &Page::Roles, kick, now));
    let op = id(app.last("access.kick").0);
    let news = aulora_api_client::News::Done {
        op,
        output: Value::Null,
    };
    let told = aulora_account::Told::News {
        number: app.number + 1,
        news,
    };
    app.call(|settings, accounts, now| settings.told(accounts, &told, now));
    assert!(app.settings.is_busy(&Page::Roles));
}

#[test]
fn a_part_of_a_page_saves_only_its_own_fields() {
    let mut app = App::owner();
    app.event(
        "workspace",
        "channel",
        fixtures::channel("general", "text", 0),
    );
    let mut access = app.workspace["access"].clone();
    let mut general = fixtures::channel("general", "text", 0);
    general["permissions"] = serde_json::to_value(Permissions::ALL).unwrap();
    access["channels"] = json!([general]);
    app.event("workspace", "access", access);
    app.server.insert("access.overrides", json!([]));
    let page = Page::Channel(id("general"));
    app.open(&page);
    let allows = Grants {
        allow: Permissions::of(&[Permission::SendMessages]),
        ..Grants::default()
    };
    app.write(&page, Field::ForRole(id("guest")), &allows.text());
    app.write(&page, Field::Name, "plans");
    app.call(|settings, accounts, now| {
        settings.save_some(accounts, &page, &[Field::Name, Field::About], now)
    });
    assert_eq!(app.count("access.update_channel"), 1);
    assert_eq!(app.count("access.set_overrides"), 0);
    // The half-made rights are still there, for whoever goes back to them.
    assert!(
        app.settings
            .changed(&page)
            .contains(&Field::ForRole(id("guest")))
    );
}

/// Mira manages one channel, and the server keeps these people out of it.
fn at_channel(out: &[&str]) -> (App, Page) {
    let mut app = App::new();
    let mut channel = fixtures::channel("c", "text", 0);
    channel["permissions"] = rights(&[Permission::ManageChannels]);
    app.workspace = fixtures::workspace(&[], &[channel]);
    app.welcome();
    app.belongs();
    app.server.insert("access.overrides", kept_out_of(out));
    let page = Page::Channel(id("c"));
    app.open(&page);
    (app, page)
}

fn kept_out_of(people: &[&str]) -> Value {
    let one = |user: &&str| {
        json!({"target": {"type": "member", "id": user}, "allow": "0",
            "deny": rights(&[Permission::ViewChannel])})
    };
    people.iter().map(one).collect()
}

#[test]
fn it_is_known_before_who_stays_in_a_channel_that_becomes_private() {
    let (mut app, _) = at_channel(&[]);
    let question = Staying { channel: id("c") };
    assert!(app.settings.answer(&question).value.is_none());
    app.server
        .insert("access.staying", json!(["mira", "sam", "theo"]));
    let people = ["Sam", "Theo"].map(|name| fixtures::person(&name.to_lowercase(), name, None));
    app.server.insert("people.by_id", json!(people));
    app.call(|_, _, _| Step::default());
    let people = app.settings.answer(&question).value.unwrap();
    assert_eq!(
        crate::words::staying(people, app.account()),
        "These people stay in it: You, Sam and Theo. Nobody else can see this channel then, \
         until somebody lets them in."
    );
    let alone = crate::words::staying(&[id("mira")], app.account());
    assert!(alone.starts_with("Only you stay in it. "), "{alone}");
    let many: Vec<Id> = (0..25).map(|n| id(&format!("p{n}"))).collect();
    let many = crate::words::staying(&many, app.account());
    assert!(many.contains(" and 5 more. "), "{many}");
}

#[test]
fn whoever_is_kept_out_is_added_to_the_newest_list() {
    let (mut app, page) = at_channel(&["theo"]);
    let keep = |app: &mut App, user: &str, out: bool| {
        app.call(|settings, accounts, now| {
            settings.keep_out(accounts, &id("c"), &id(user), out, now)
        });
    };
    // Somebody else has kept Ana out a moment ago, and nothing has said so here.
    app.server
        .insert("access.overrides", kept_out_of(&["theo", "ana"]));
    keep(&mut app, "sam", true);
    let (_, args) = app.last("access.block_users");
    assert_eq!(
        *args,
        json!({"channel": "c", "users": ["theo", "ana", "sam"]})
    );

    // The next one waits for that, because the whole list goes out.
    keep(&mut app, "lena", true);
    assert_eq!(app.count("access.block_users"), 1);
    assert!(app.settings.problem(&page).unwrap().contains("Wait"));
    let all = kept_out_of(&["theo", "ana", "sam"]);
    app.server.insert("access.overrides", all);
    app.done("access.block_users", Value::Null);
    keep(&mut app, "theo", false);
    let (_, args) = app.last("access.block_users");
    assert_eq!(args["users"], json!(["ana", "sam"]));
    app.done("access.block_users", Value::Null);

    // Nothing to do is no command.
    keep(&mut app, "ana", true);
    assert_eq!(app.count("access.block_users"), 2);
    assert_eq!(app.says.last(), Some(&Say::Done { page }));
}

#[test]
fn nobody_is_kept_out_by_a_guess() {
    let (mut app, page) = at_channel(&["theo"]);
    let keep = |app: &mut App| {
        app.call(|settings, accounts, now| {
            settings.keep_out(accounts, &id("c"), &id("sam"), true, now)
        });
    };
    // The server can't say how things are, so nothing changes.
    app.server.remove("access.overrides");
    keep(&mut app);
    app.refuse("access.overrides", Code::Denied);
    assert_eq!(app.count("access.block_users"), 0);
    assert_eq!(app.settings.problem(&page), Some("Not like this."));
    assert!(!app.settings.is_busy(&page));

    app.cut();
    keep(&mut app);
    assert_eq!(app.count("access.block_users"), 0);
    assert!(app.settings.problem(&page).unwrap().contains("offline"));
}
