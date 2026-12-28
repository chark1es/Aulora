//! One small workspace with something of everything that identity and access
//! import, and some rows that other features will.
use crate::export::{ACCOUNT, Export, FROZEN, Root, TWO_FACTOR, USER};
use crate::support::KEY;
use serde_json::{Value, json};

/// Values that the 1.x code itself made. See the crypto crate's fixtures.
const FIXTURES: &str = include_str!("../../../crates/crypto/fixtures/v1.json");

pub const ISSUER: &str = "https://sso.example.test/realm";
/// More than one batch.
pub const LOG: usize = 1203;

pub fn fixtures() -> Value {
    serde_json::from_str(FIXTURES).unwrap()
}

pub fn user(export: &mut Export, id: &str, email: &str, extra: Value) {
    let mut row = json!({
        "name": format!("Person {id}"), "email": email, "emailVerified": false,
        "createdAt": (FROZEN - 500_000) as f64, "updatedAt": (FROZEN - 500_000) as f64,
    });
    let fields = extra.as_object().unwrap().clone();
    row.as_object_mut().unwrap().extend(fields);
    export.row(USER, id, row);
}

pub fn account(export: &mut Export, id: &str, user: &str, provider: &str, subject: &str) {
    let password = &fixtures()["passwords"][0]["hash"];
    let mut row = json!({
        "accountId": subject, "providerId": provider, "userId": user,
        "createdAt": (FROZEN - 400_000) as f64, "updatedAt": (FROZEN - 400_000) as f64,
    });
    if provider == "credential" {
        row["password"] = password.clone();
    }
    export.row(ACCOUNT, id, row);
}

pub fn factor(export: &mut Export, id: &str, user: &str, extra: Value) {
    let recorded = &fixtures()["factor"];
    let mut row = json!({
        "userId": user, "secret": recorded["sealedSecret"], "backupCodes": recorded["sealedCodes"],
    });
    let fields = extra.as_object().unwrap().clone();
    row.as_object_mut().unwrap().extend(fields);
    export.row(TWO_FACTOR, id, row);
}

pub fn member(export: &mut Export, id: &str, user: &str, roles: &[&str]) {
    let row = json!({"userId": user, "roleIds": roles, "joinedAt": (FROZEN - 300_000) as f64});
    export.row("members", id, row);
    for role in roles {
        let link = json!({"userId": user, "roleId": role, "joinedAt": 0.0});
        export.row(
            "memberRoles",
            &format!("{id}-{role}").replace('@', ""),
            link,
        );
    }
}

pub fn role(export: &mut Export, id: &str, key: Option<&str>, position: i32, permissions: i64) {
    let mut row = json!({
        "name": format!("Role {id}"), "position": f64::from(position),
        "permissions": permissions, "hoisted": position > 0, "mentionable": false,
    });
    if let Some(key) = key {
        row["key"] = key.into();
    }
    export.row("roles", id, row);
}

pub fn overwrite(kind: &str, target: &str, allow: i64, deny: i64) -> Value {
    json!({"targetType": kind, "targetId": target, "allow": allow, "deny": deny})
}

pub fn server(export: &mut Export, owners: &[&str]) {
    export.row(
        "server",
        "server1",
        json!({
            "name": "Ridgeline", "iconSeed": "ridge", "description": "A synthetic team",
            "ownerId": owners[0], "ownerIds": owners, "memberCount": 5.0,
            "settings": {
                "signupEnabled": true, "inviteOnly": true, "kanbanEnabled": true,
                "allowedEmailDomains": ["@Example.com", "example.com"], "videoEnabled": false,
                "maxCallParticipants": 12.0,
            },
        }),
    );
}

fn people(export: &mut Export) {
    user(
        export,
        "owner",
        "owner@example.com",
        json!({"emailVerified": true}),
    );
    // Never verified, and protected by a second factor.
    user(
        export,
        "mira",
        " Mira@Example.com",
        json!({"twoFactorEnabled": true}),
    );
    user(
        export,
        "theo",
        "theo@example.com",
        json!({"emailVerified": true}),
    );
    user(
        export,
        "sam",
        "sam@example.com",
        json!({"emailVerified": true}),
    );
    // A sign-up that was cut short.
    user(export, "half", "half@example.com", json!({}));
    // An enrollment that was never confirmed.
    user(export, "ada", "ada@example.com", json!({}));
    account(export, "a1", "owner", "credential", "owner");
    account(export, "a2", "mira", "credential", "mira");
    account(export, "a3", "theo", "github", "4711");
    account(export, "a4", "sam", "oidc", "sso-4712");
    account(export, "a5", "ada", "credential", "ada");
    account(export, "a6", "deleted", "credential", "deleted");
    factor(
        export,
        "t1",
        "mira",
        json!({"verified": true, "failedVerificationCount": 2.0, "lockedUntil": null}),
    );
    factor(export, "t2", "ada", json!({"verified": false}));
    export.row(
        "_components/betterAuth/session",
        "live1",
        json!({"userId": "owner", "token": "synthetic", "expiresAt": 9e12}),
    );
}

fn access(export: &mut Export, root: &Root) {
    server(export, &["owner", "theo"]);
    role(export, "r0", Some("@everyone"), 0, 1 | 1 << 12 | 1 << 21);
    role(export, "r1", None, 1, 1 << 19);
    role(export, "r2", None, 2, 1 << 22);
    member(export, "m1", "owner", &["@everyone"]);
    member(export, "m2", "mira", &["@everyone", "r1", "long-gone"]);
    // The owner `theo` has no row, and is a member all the same.
    member(export, "m3", "sam", &["@everyone", "r2"]);
    member(export, "m4", "bot_b1", &[]);
    // What a deletion that was cut short leaves.
    member(export, "m5", "deleted", &["@everyone"]);
    export.change("members", "m2", |row| {
        row["nickname"] = "Mi".into();
        row["timeoutUntil"] = ((FROZEN + 3_600_000) as f64).into();
    });
    export.row(
        "categories",
        "k1",
        json!({
            "name": "Work", "position": 0.0,
            "overrides": [
                overwrite("role", "@everyone", 0, 1),
                overwrite("role", "r1", 1, 1),
                overwrite("role", "long-gone", 1, 0),
                overwrite("member", "deleted", 1, 0),
            ],
        }),
    );
    let channel = |category: Option<&str>, kind: &str, name: Option<&str>| {
        let mut row = json!({"kind": kind, "overrides": [], "archived": false});
        if let Some(category) = category {
            row["categoryId"] = category.into();
        }
        if let Some(name) = name {
            row["nameCiphertext"] = root.seal("1", "channel.name", "", name).into();
        }
        row
    };
    let mut general = channel(None, "text", Some("general"));
    general["position"] = 0.0.into();
    general["topicCiphertext"] = root.seal("2", "channel.topic", "", "Everything").into();
    export.row("channels", "c1", general);
    let mut limited = channel(Some("k1"), "text", Some("limited"));
    limited["overrides"] = json!([
        overwrite("member", "sam", 0, 1 << 12),
        overwrite("member", "mira", 1 << 12, 0),
        // Two entries for one target count as one.
        overwrite("member", "mira", 1 << 17, 1 << 21),
    ]);
    export.row("channels", "c2", limited);
    let mut private = channel(Some("deleted-category"), "voice", Some("inner circle"));
    private["private"] = true.into();
    export.row("channels", "c3", private);
    let mut direct = channel(None, "dm", None);
    direct["dmKey"] = "dm:mira:sam".into();
    export.row("channels", "c4", direct);
    // From before names were sealed. 1.x still shows it.
    let mut old = channel(None, "text", None);
    old["nameCiphertext"] = "plain name".into();
    old["archived"] = true.into();
    export.row("channels", "c5", old);
    for (id, channel, user) in [
        ("cm1", "c3", "mira"),
        ("cm2", "c3", "owner"),
        ("cm3", "c4", "mira"),
        ("cm4", "c4", "sam"),
        ("cm5", "c4", "sam"),
        ("cm6", "c3", "deleted"),
        ("cm7", "deleted-channel", "sam"),
    ] {
        let row = json!({"channelId": channel, "userId": user, "joinedAt": 5.0});
        export.row("channelMembers", id, row);
    }
    export.row(
        "bots",
        "b1",
        json!({
            "userId": "bot_b1", "name": "Helper", "language": "python", "enabled": true,
            "grants": 1 | 1 << 12, "allowedChannelIds": ["c1", "deleted-channel"],
            "createdBy": "owner", "createdAt": 7.0, "revision": 1.0, "restartNonce": 0.0,
            "status": "running", "statusAt": 8.0,
        }),
    );
    for (id, user, expires) in [
        ("ban1", "half", Some(FROZEN + 5_000)),
        ("ban2", "half", None),
        ("ban3", "half", Some(FROZEN + 9_000)),
        // Someone who deleted their account after the ban.
        ("ban4", "deleted", Some(FROZEN - 5_000)),
    ] {
        let mut row = json!({"userId": user, "actorId": "owner", "reason": id, "at": 6.0});
        if let Some(expires) = expires {
            row["expiresAt"] = (expires as f64).into();
        }
        export.row("bans", id, row);
    }
}

fn invitations(export: &mut Export) {
    let code = |text: &str| crate::export::sha256(text.as_bytes());
    export.row(
        "invites",
        "i1",
        json!({"code": code("OLD"), "createdBy": "owner", "maxUses": 0.0, "uses": 3.0}),
    );
    export.row(
        "invites",
        "i2",
        json!({
            "code": code("MA1L"), "createdBy": "owner", "maxUses": 1.0, "uses": 0.0,
            "kind": "email", "restrictedEmail": "New@Example.com", "codeHint": "MA1L",
            "expiresAt": (FROZEN + 1_000_000) as f64, "emailStatus": "sent",
        }),
    );
    for (id, invite) in [("ir1", "i1"), ("ir2", "deleted-invite")] {
        let row = json!({"inviteId": invite, "userId": "sam", "at": 9.0});
        export.row("inviteRedemptions", id, row);
    }
    export.row(
        "inviteAllowlist",
        "al1",
        json!({"pattern": "@example.com", "kind": "domain", "addedBy": "owner", "addedAt": 9.0}),
    );
    for number in 0..LOG {
        let actor = match number {
            0 => "setup:anonymous",
            1 => "system",
            _ => "owner",
        };
        let row = json!({
            "actorId": actor, "action": "role.create", "targetId": "r1",
            "meta": format!(r#"{{"number":{number}}}"#), "at": number as f64,
        });
        export.row("auditLog", &format!("log{number:05}"), row);
    }
}

fn settings(export: &mut Export, root: &Root) {
    export.row(
        "instanceSettings",
        "is1",
        json!({
            "storageQuotaBytes": 0.0, "maxUploadBytes": 1.0, "pushRelayEnabled": false,
            "backupsEnabled": false, "authProviders": {"google": false, "github": true},
        }),
    );
    for (key, value) in [
        ("OIDC_ISSUER", ISSUER),
        ("OIDC_DISCOVERY_URL", "https://sso.example.test/.well-known"),
        ("OIDC_CLIENT_ID", "aulora"),
        ("OIDC_CLIENT_SECRET", "synthetic"),
        // Another feature's.
        ("LIVEKIT_URL", "wss://media.example.test"),
    ] {
        let row = json!({
            "key": key, "valueCiphertext": root.seal("2", "env-override", key, value),
            "updatedAt": 4.0, "updatedBy": "former-owner",
        });
        export.row("envOverrides", &format!("env-{key}"), row);
    }
    export.row(
        "emailSettings",
        "mail1",
        json!({
            "provider": "smtp", "from": "Aulora <aulora@example.com>",
            "smtpHost": "Mail.example.com", "smtpPort": 465.0, "smtpSecure": true,
            "smtpUser": "aulora",
            "smtpPasswordCiphertext": root.seal("2", "email-setting", "smtp-password", "synthetic"),
        }),
    );
    for (user, channel, extra) in [
        ("mira", Some("c4"), json!({"pinned": true, "pinnedAt": 3.0})),
        ("mira", Some("c1"), json!({"hidden": true})),
        ("sam", None, json!({})),
    ] {
        let mut row = json!({"userId": user, "scope": "channel", "level": "all"});
        if let Some(channel) = channel {
            row["channelId"] = channel.into();
        }
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        let id = format!("np-{user}-{}", channel.unwrap_or("all"));
        export.row("notificationPrefs", &id, row);
    }
}

/// Content of other features, under both key versions.
fn conversation(export: &mut Export, root: &Root) {
    for (id, version) in [("msg1", "1"), ("msg2", "2")] {
        let row = json!({
            "channelId": "c1", "authorId": "mira", "attachmentIds": [], "mentionUserIds": [],
            "ciphertext": root.seal(version, "message", "c1", "Ship it on Friday"),
        });
        export.row("messages", id, row);
    }
    let bytes = root.seal_file("1", "upload1", b"plan");
    export.objects.insert("object1".into(), bytes);
    export.row(
        "files",
        "f1",
        json!({
            "storageId": "object1", "sealedStorageId": "upload1", "uploaderId": "mira",
            "sizeBytes": 4.0, "keyVersion": "1", "channelId": "c1",
        }),
    );
}

/// Boards with everything that 1.x kept about them. `sam` may do anything there,
/// and `mira` may not even look any more.
fn boards(export: &mut Export, root: &Root) {
    let mut board = |id: &str, version: &str, members: &[&str], extra: Value| {
        let content = json!({
            "name": format!("Board {id}"), "description": "",
            "columns": [{"id": "todo", "name": "To do", "wipLimit": 3}, {"id": "done", "name": "Done"}],
            "labels": [{"id": "bug", "name": "Bug", "color": "#ff0000"}],
        });
        let mut row = json!({
            "contentCiphertext": root.seal(version, "kanban.board", id, &content.to_string()),
            "private": false, "memberIds": members, "creatorId": "owner", "archived": false,
            "updatedAt": 11.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("kanbanBoards", id, row);
    };
    board("kb1", "1", &["owner"], json!({}));
    // Made by someone who is gone, and with them on its list.
    board(
        "kb2",
        "2",
        &["mira", "deleted"],
        json!({"private": true, "creatorId": "former-boss"}),
    );
    // Deleted just before the freeze.
    board(
        "kb3",
        "2",
        &["owner"],
        json!({"deleted": true, "archived": true}),
    );

    let mut card = |id: &str, board: &str, version: &str, extra: Value| {
        let content = json!({
            "title": format!("Card {id}"), "notes": "Private plans",
            "checklist": [{"id": "x", "text": "Check", "done": true}],
            "githubLinks": ["https://github.com/acme/app/issues/1"],
        });
        let mut row = json!({
            "boardId": board, "columnId": "todo", "position": 0.0, "labelIds": [],
            "contentCiphertext": root.seal(version, "kanban.card", id, &content.to_string()),
            "assigneeIds": [], "priority": "none", "fileIds": [], "creatorId": "mira",
            "archived": false, "trackedMs": 0.0, "updatedAt": 12.0, "revision": 0.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("kanbanCards", id, row);
    };
    card(
        "kc1",
        "kb1",
        "1",
        json!({
            "labelIds": ["bug"], "assigneeIds": ["sam", "former-boss"], "priority": "high",
            "startAt": 100.0, "dueAt": 200.0, "estimateMinutes": 90.5, "revision": 4.0,
            "fileIds": ["f2", "gone-file", "f3"], "trackedMs": 100.0, "timerUserId": "sam",
            "timerStartedAt": (FROZEN - 5_000) as f64,
        }),
    );
    // Left running by someone who may not use boards any more.
    card(
        "kc2",
        "kb2",
        "2",
        json!({
            "trackedMs": 1.0, "timerUserId": "mira", "timerStartedAt": (FROZEN - 7_000) as f64,
        }),
    );
    card(
        "kc3",
        "kb1",
        "2",
        json!({"archived": true, "position": 1.0, "columnId": "done"}),
    );
    card("kc4", "kb3", "2", json!({}));
    for (id, card, author) in [
        ("kco1", "kc1", "mira"),
        ("kco2", "kc1", "former-boss"),
        ("kco3", "kc4", "mira"),
        ("kco4", "gone-card", "mira"),
    ] {
        let sealed = root.seal("1", "kanban.comment", id, "Looks good");
        let row = json!({
            "cardId": card, "authorId": author, "bodyCiphertext": sealed, "updatedAt": 5e12,
        });
        export.row("kanbanComments", id, row);
    }
    let line = root.seal("2", "kanban.activity", "ka1", "Created card");
    let row = json!({"cardId": "kc1", "actorId": "mira", "bodyCiphertext": line, "at": 13.0});
    export.row("kanbanActivity", "ka1", row);
    for id in ["f2", "f3"] {
        let row = json!({
            "storageId": "object1", "sealedStorageId": "upload1", "uploaderId": "mira",
            "sizeBytes": 4.0, "keyVersion": "1", "kanbanBoardId": "kb1",
        });
        export.row("files", id, row);
    }
}

fn notes(export: &mut Export, root: &Root) {
    // The inner folder comes first.
    for (id, parent) in [
        ("nf2", Some("nf1")),
        ("nf1", None),
        ("nf3", Some("gone-folder")),
    ] {
        let mut row = json!({
            "nameCiphertext": root.seal("1", "workspaceNote.folder", id, "Plans"),
            "position": 0.0, "creatorId": "mira", "createdAt": 1.0, "updatedAt": 2.0,
        });
        if let Some(parent) = parent {
            row["parentId"] = parent.into();
        }
        export.row("noteFolders", id, row);
    }
    export.row(
        "noteTags",
        "nt1",
        json!({
            "nameCiphertext": root.seal("2", "workspaceNote.tag", "nt1", "Draft"),
            "color": "#aabbcc", "creatorId": "mira", "createdAt": 3.0,
        }),
    );
    let mut page = |id: &str, extra: Value| {
        let seal = |text: &str| root.seal("2", "workspaceNote.page", id, text);
        let mut row = json!({
            "titleCiphertext": seal("Launch"), "bodyCiphertext": seal("# First line\nSecond"),
            "tagIds": [], "creatorId": "mira", "lastEditorId": "mira", "archived": false,
            "createdAt": 4.0, "updatedAt": 5.0, "revision": 0.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("notePages", id, row);
    };
    page(
        "np1",
        json!({
            "folderId": "nf2", "tagIds": ["nt1", "gone-tag"], "revision": 2.0,
            "lastEditorId": "former-boss",
        }),
    );
    page("np2", json!({"folderId": "gone-folder", "archived": true}));
    let snapshot = |id: &str, body: &str| {
        let text = json!({"title": "Launch", "body": body, "folderId": null, "tagIds": []});
        root.seal("1", "workspaceNote.revision", id, &text.to_string())
    };
    // Not in the order in which they were made.
    for (id, note, action, at, made) in [
        ("nr3", "np1", "updated", 30.0, 3.0),
        ("nr1", "np1", "created", 10.0, 1.0),
        ("nr2", "np1", "renamed", 20.0, 2.0),
        ("nr4", "np2", "created", 10.0, 1.0),
        ("nr5", "gone-note", "created", 10.0, 1.0),
    ] {
        let mut row = json!({
            "noteId": note, "actorId": "former-boss", "action": action, "at": at,
            "afterCiphertext": snapshot(id, "after"),
        });
        if action != "created" {
            row["beforeCiphertext"] = snapshot(id, "before").into();
        }
        export.row("noteRevisions", id, row);
        export.change("noteRevisions", id, |row| {
            row["_creationTime"] = (FROZEN as f64 - 1e6 + made).into();
        });
    }
}

pub fn keys(export: &mut Export) {
    for (version, status) in export.versions.clone() {
        let mut row = json!({
            "keyVersion": version, "provider": "local", "kekId": "aulora-kek", "status": status,
            "createdAt": 1_000.0,
        });
        if status == "retired" {
            row["retiredAt"] = 2_000.0.into();
        }
        export.row("encryptionKeys", &format!("key{version}"), row);
    }
}

pub fn workspace() -> Export {
    let root = Root::key(KEY);
    let mut export = Export::empty();
    export.versions = vec![("1", "retired"), ("2", "active"), ("0", "retired")];
    export.active = "2";
    export.providers = json!([
        {"id": "github", "type": "oauth", "displayName": "GitHub"},
        {"id": "oidc", "type": "oidc", "displayName": "SSO", "issuer": ISSUER},
    ]);
    people(&mut export);
    access(&mut export, &root);
    invitations(&mut export);
    settings(&mut export, &root);
    conversation(&mut export, &root);
    boards(&mut export, &root);
    notes(&mut export, &root);
    keys(&mut export);
    export
}
