//! One small workspace with something of everything that identity, access and
//! people import, and some rows that other features will.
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
                "maxCallParticipants": 12.0, "disablePipVideo": true, "disableAutoDegrade": false,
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
            "storageQuotaBytes": 5_368_709_120_f64, "maxUploadBytes": 52_428_800.0,
            "pushRelayEnabled": true, "pushRelayUrl": "https://push.example.test",
            "serverId": "ridgeline", "backupsEnabled": false,
            "backupsChangedAt": 4.0, "authProviders": {"google": false, "github": true},
        }),
    );
    for (key, value) in [
        ("OIDC_ISSUER", ISSUER),
        ("OIDC_DISCOVERY_URL", "https://sso.example.test/.well-known"),
        ("OIDC_CLIENT_ID", "aulora"),
        ("OIDC_CLIENT_SECRET", "synthetic"),
        // The other settings of the server.
        ("TURN_URLS", "turn:relay.example.test:3478"),
        ("AUTH_RATE_LIMIT_MAX", "60"),
        // 2.0 has none of it, and 1.x ignored the last two.
        ("AULORA_ICE_SERVERS", "[]"),
        ("LIVEKIT_URL", "wss://media.example.test"),
        ("PUSH_RELAY_URL", "https://ignored.example.test"),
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

/// A message whose text is its ID.
pub fn message(
    export: &mut Export,
    root: &Root,
    (id, channel, author): (&str, &str, &str),
    at: f64,
    extra: Value,
) {
    let mut row = json!({
        "_creationTime": at, "channelId": channel, "authorId": author, "attachmentIds": [],
        "mentionUserIds": [], "ciphertext": root.seal("2", "message", channel, id),
    });
    let fields = extra.as_object().unwrap().clone();
    row.as_object_mut().unwrap().extend(fields);
    export.row("messages", id, row);
}

/// After `msg1` and `msg2`, and in the order of the numbers.
fn talk(export: &mut Export, root: &Root) {
    export.change("messages", "msg1", |row| {
        row["pinnedAt"] = 77.0.into();
        // 1.x counted the deleted reply too.
        row["replyCount"] = 3.0.into();
        row["replyParticipantIds"] = json!(["theo", "owner", "sam"]);
    });
    let gone = json!({
        "attachmentIds": ["f1"], "mentionUserIds": ["theo"], "threadRootId": "msg1",
        "replyToId": "msg4", "editedAt": 78.0, "deletedAt": 79.0,
    });
    for (number, id, channel, author, extra) in [
        (
            3,
            "msg3",
            "c1",
            "deleted",
            json!({"replyToId": "msg1", "mentionUserIds": ["mira", "deleted", "sam", "mira"],
                "mentionChannelIds": ["c2"], "mentionCategoryIds": ["k1"],
                "attachmentIds": ["f1"], "editedAt": 80.0}),
        ),
        (
            4,
            "msg4",
            "c1",
            "sam",
            json!({"threadRootId": "msg1", "mentionUserIds": ["mira", "owner"]}),
        ),
        (5, "msg5", "c1", "owner", gone),
        (
            6,
            "msg6",
            "c1",
            "owner",
            json!({"systemKind": "pin", "systemActorId": "owner", "systemTargetId": "msg1"}),
        ),
        // Everyone was written into the list for older clients.
        (
            7,
            "msg7",
            "c1",
            "sam",
            json!({"mentionEveryone": true, "mentionUserIds": ["mira", "owner", "theo", "sam"],
                "broadcastDirectUserIds": ["mira"]}),
        ),
        (8, "msg8", "c1", "sam", json!({"replyToId": "long-gone"})),
        (9, "msg9", "c1", "sam", json!({"threadRootId": "long-gone"})),
        (
            10,
            "msg10",
            "c1",
            "mira",
            json!({"deletedAt": 81.0, "pinnedAt": 80.0, "mentionHere": true}),
        ),
        (11, "msg11", "deleted-channel", "mira", json!({})),
        (12, "msg12", "c4", "sam", json!({})),
        (13, "msg13", "c1", "webhook_w1", json!({})),
        (14, "msg14", "c1", "theo", json!({"threadRootId": "msg1"})),
    ] {
        let at = (FROZEN - 200_000 + number * 1000) as f64 + 0.25;
        message(export, root, (id, channel, author), at, extra);
    }
    for (id, message, user, version, emoji) in [
        ("x1", "msg2", "mira", "1", "👍"),
        ("x2", "msg2", "owner", "2", "🎉"),
        ("x3", "msg2", "sam", "2", "👍"),
        ("x4", "msg2", "sam", "1", "👍"),
        ("x5", "msg10", "sam", "2", "👍"),
        ("x6", "msg2", "deleted", "2", "👍"),
    ] {
        let sealed = root.seal(version, "reaction", message, emoji);
        let row = json!({"messageId": message, "userId": user, "emojiCiphertext": sealed});
        export.row("reactions", id, row);
    }
    for (id, user, channel, message) in [
        ("rs1", "mira", "c1", Some("msg2")),
        ("rs2", "sam", "c1", None),
        ("rs3", "sam", "c4", Some("long-gone")),
        ("rs4", "deleted", "c1", Some("msg2")),
        // A reply, and one that was deleted.
        ("rs5", "owner", "c1", Some("msg5")),
        ("rs6", "mira", "c2", Some("msg2")),
    ] {
        let mut row = json!({"userId": user, "channelId": channel, "mentionCount": 9.0});
        if let Some(message) = message {
            row["lastReadMessageId"] = message.into();
        }
        export.row("readStates", id, row);
    }
    // `theo` replied before 1.x kept this list.
    for (id, user, message, mentioned, participated) in [
        ("tp1", "sam", "msg1", false, Some(true)),
        ("tp2", "mira", "msg1", true, Some(false)),
        ("tp3", "owner", "msg1", false, None),
        ("tp4", "deleted", "msg1", true, None),
        ("tp5", "sam", "long-gone", true, None),
        ("tp6", "sam", "msg4", true, None),
    ] {
        let mut row = json!({
            "userId": user, "threadRootId": message, "channelId": "c1", "lastReplyAt": 1.0,
            "mentioned": mentioned,
        });
        if let Some(participated) = participated {
            row["participated"] = participated.into();
        }
        export.row("threadParticipants", id, row);
    }
    export.row(
        "broadcastMentionJobs",
        "bj1",
        json!({"messageId": "msg7", "cursor": "synthetic", "userIds": ["mira"]}),
    );
}

/// What a client makes, and shows once. 1.x stored its digest.
pub fn secret(prefix: &str) -> String {
    format!("{prefix}{}", "k".repeat(43))
}

/// The bot `b1` with its code, tokens and webhooks.
fn programs(export: &mut Export, root: &Root) {
    let digest = |prefix: &str| crate::export::sha256(secret(prefix).as_bytes());
    let env = root.seal("1", "bot.env", "b1", r#"{"KEY":"synthetic-value"}"#);
    export.change("bots", "b1", |row| {
        row["revision"] = 7.0.into();
        row["tokenHash"] = digest("abt_").into();
        row["tokenLast4"] = "kkkk".into();
        row["hostedTokenHash"] = crate::export::sha256(b"another").into();
        row["envCiphertext"] = env.as_str().into();
    });
    // It runs somewhere else, or nowhere.
    export.row(
        "bots",
        "b2",
        json!({
            "userId": "bot_b2", "name": "Elsewhere", "description": "Counts", "enabled": true,
            "language": "typescript", "grants": 0, "createdBy": "former-owner", "createdAt": 9.0,
            "revision": 1.0, "restartNonce": 0.0, "status": "stopped", "statusAt": 9.0,
        }),
    );
    for (id, bot, path, version, text) in [
        ("bf1", "b1", "main.py", "1", "print('é')\n"),
        ("bf2", "b1", "lib/util.py", "2", ""),
        ("bf3", "gone", "main.py", "2", "x"),
    ] {
        let sealed = root.seal(version, "bot.file", bot, text);
        let row = json!({"botId": bot, "path": path, "contentCiphertext": sealed});
        export.row("botFiles", id, row);
    }
    for (id, stream, at, text) in [
        ("bl1", "stderr", 30.0, "third"),
        ("bl2", "stdout", 10.0, "first"),
        ("bl3", "system", 20.0, "second"),
    ] {
        let sealed = root.seal("2", "bot.log", "b1", text);
        let row = json!({"botId": "b1", "stream": stream, "textCiphertext": sealed, "at": at});
        export.row("botLogs", id, row);
    }
    let later = (FROZEN + 9_000_000) as f64;
    for (id, creator, scope, bots, ends) in [
        ("mt1", "owner", "write", None, later),
        ("mt2", "owner", "read", Some(json!(["b1", "gone"])), later),
        ("mt3", "owner", "read", Some(json!(["gone"])), later),
        ("mt4", "owner", "read", None, 5.0),
        ("mt5", "deleted", "read", None, later),
    ] {
        let hash = if id == "mt1" {
            digest("amt_")
        } else {
            crate::export::sha256(id.as_bytes())
        };
        let mut row = json!({
            "name": "Editor", "tokenHash": hash, "tokenLast4": "kkkk", "scope": scope,
            "createdBy": creator, "createdAt": 3.0, "expiresAt": ends,
        });
        if let Some(bots) = bots {
            row["botIds"] = bots;
        }
        export.row("botMcpTokens", id, row);
    }
    for (id, channel, extra) in [
        (
            "w1",
            "c1",
            json!({"tokenHash": digest("awh_"), "tokenLast4": "kkkk", "lastUsedAt": 6.0}),
        ),
        ("w2", "c1", json!({"deletedAt": 7.0})),
        (
            "w3",
            "deleted-channel",
            json!({"tokenHash": crate::export::sha256(b"w3"), "tokenLast4": "kkkk"}),
        ),
    ] {
        let mut row = json!({
            "userId": format!("webhook_{id}"), "channelId": channel, "name": format!("Hook {id}"),
            "createdBy": "former-owner", "createdAt": 5.0,
        });
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("webhooks", id, row);
    }
}

/// Synthetic: no licensing server ever made these.
pub fn license_key(letter: char) -> String {
    format!("AULORA2_{}", letter.to_string().repeat(43))
}

/// A license that replaced an older one. The older one has a month whose last
/// report was accepted, and one that waits for it.
fn license(export: &mut Export, root: &Root) {
    let digest = |key: &str| crate::export::sha256(key.as_bytes());
    let (old, new) = (license_key('o'), license_key('n'));
    export.change("server", "server1", |row| {
        row["licenseKey"] = new.clone().into();
        row["licenseValidation"] = json!({
            "keyHash": digest(&new), "licenseId": "license-2",
            "billingModel": "monthly-active-users", "state": "active", "tier": "commercial",
            "licensee": "Ridgeline Inc", "issuedAt": (FROZEN - 9_000_000) as f64,
            "expiresAt": (FROZEN + 2_000_000_000) as f64, "checkedAt": (FROZEN - 600_000) as f64,
            "validUntil": (FROZEN + 3_000_000) as f64, "note": "Verified", "tags": ["nonprofit"],
            "seats": 3.0,
        });
    });
    for (id, license, version, key) in [
        ("lk1", "license-1", "1", &old),
        ("lk2", "license-2", "2", &new),
    ] {
        let row = json!({
            "licenseId": license, "keyHash": digest(key), "instanceId": "server1",
            "ciphertext": root.seal(version, "license-report-key", license, key),
        });
        export.row("licenseReportKeys", id, row);
    }
    let mut month = |id: &str, license: &str, month: &str, users: f64, extra: Value| {
        let mut row = json!({"licenseId": license, "month": month, "activeUsers": users});
        let fields = extra.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("licenseUsageMonths", id, row);
    };
    let reported = json!({"reportedAt": 5.0, "reportedUsers": 7.0, "finalReported": true});
    month("lm1", "license-1", "2026-10", 7.0, reported);
    let provisional = json!({"reportedAt": 6.0, "reportedUsers": 1.0, "finalReported": false});
    month("lm2", "license-1", "2026-11", 2.0, provisional);
    month("lm3", "license-2", "2026-12", 1.0, json!({}));
    for (id, license, month, user) in [
        ("la1", "license-1", "2026-10", "mira"),
        ("la2", "license-1", "2026-11", "mira"),
        // Someone who has left still counts.
        ("la3", "license-1", "2026-11", "deleted"),
        ("la4", "license-1", "2026-11", "mira"),
        ("la5", "license-2", "2026-12", "owner"),
    ] {
        let row = json!({"licenseId": license, "month": month, "userId": user});
        export.row("licenseActivity", id, row);
    }
    export.row(
        "backups",
        "backup1",
        json!({"trigger": "cron", "status": "succeeded", "startedAt": 5.0, "sizeBytes": 9.0}),
    );
}

/// What people say about themselves and others, and what wakes them.
fn personal(export: &mut Export, root: &Root) {
    let bio = root.seal("1", "member.bio", "", "Climbs mountains");
    export.change("members", "m2", |row| {
        row["bioCiphertext"] = bio.clone().into();
        row["avatarStorageId"] = "object1".into();
    });
    export.change("members", "m4", |row| {
        row["bioCiphertext"] = bio.clone().into();
    });
    for (id, author, about) in [
        ("un1", "mira", "theo"),
        ("un2", "theo", "bot_b1"),
        ("un3", "deleted", "mira"),
        ("un4", "mira", "deleted"),
    ] {
        let record = format!("{}:{author}:{about}", author.len());
        let row = json!({
            "authorId": author, "targetUserId": about, "updatedAt": 11.0,
            "bodyCiphertext": root.seal("2", "userNote", &record, &format!("About {about}")),
        });
        export.row("userNotes", id, row);
    }
    let text = |text: &str| root.seal("2", "presence.status", "", text);
    for (id, user, status, manual, custom) in [
        ("ps1", "mira", "dnd", Some(true), Some(text("In a cave"))),
        ("ps2", "sam", "offline", Some(true), None),
        ("ps3", "owner", "online", Some(false), Some(text("Hiring"))),
        ("ps4", "theo", "idle", None, None),
        ("ps5", "deleted", "dnd", Some(true), None),
    ] {
        let mut row = json!({
            "userId": user, "status": status, "lastHeartbeat": 12.0, "lastOnlineAt": 12.0,
        });
        if let Some(manual) = manual {
            row["manual"] = manual.into();
        }
        if let Some(custom) = custom {
            row["customStatusCiphertext"] = custom.into();
        }
        export.row("presence", id, row);
    }
    let browser = json!({
        "endpoint": "https://push.example.test/shared",
        "keys": {"p256dh": "synthetic", "auth": "synthetic"},
    })
    .to_string();
    for (id, user, platform, token, seen) in [
        // Mira signed in on Sam's browser later.
        ("dv1", "sam", "web", Some(browser.as_str()), 20.0),
        ("dv2", "mira", "web", Some(browser.as_str()), 30.0),
        ("dv3", "mira", "ios", Some("apns-token"), 25.0),
        (
            "dv4",
            "theo",
            "unifiedpush",
            Some("http://ntfy.home:8080/up"),
            26.0,
        ),
        ("dv5", "theo", "desktop", None, 27.0),
        // 1.x never woke one that only called itself mobile.
        ("dv6", "theo", "mobile", Some("fcm-token"), 28.0),
        ("dv7", "deleted", "ios", Some("apns-gone"), 29.0),
    ] {
        let mut row = json!({"userId": user, "platform": platform, "lastSeen": seen});
        if let Some(token) = token {
            row["pushToken"] = token.into();
        }
        export.row("devices", id, row);
    }
    let far = (FROZEN + 100 * 365 * 86_400_000) as f64;
    for (id, user, channel, fields) in [
        (
            "np1",
            "mira",
            None,
            json!({"level": "mentions", "suppressMassMentions": true}),
        ),
        // The button that mutes a channel.
        (
            "np2",
            "mira",
            Some("c2"),
            json!({"level": "nothing", "muteUntil": far}),
        ),
        (
            "np3",
            "sam",
            Some("c1"),
            json!({"level": "nothing", "muteUntil": (FROZEN + 90_000_000) as f64}),
        ),
        (
            "np4",
            "sam",
            Some("deleted-channel"),
            json!({"level": "all"}),
        ),
        ("np5", "deleted", None, json!({"level": "all"})),
    ] {
        let mut row = json!({"userId": user, "scope": "server"});
        if let Some(channel) = channel {
            row["scope"] = "channel".into();
            row["channelId"] = channel.into();
        }
        let fields = fields.as_object().unwrap().clone();
        row.as_object_mut().unwrap().extend(fields);
        export.row("notificationPrefs", id, row);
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
    talk(export, root);
    // Pasted GitHub tokens, one of them twice and one of someone who is gone.
    for (id, version, user) in [
        ("kg1", "1", "mira"),
        ("kg2", "2", "mira"),
        ("kg3", "2", "long-gone"),
    ] {
        let sealed = root.seal(version, "kanban.github", user, "synthetic-pasted-value");
        let row = json!({"userId": user, "tokenCiphertext": sealed});
        export.row("kanbanGithub", id, row);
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

/// Planned calls, a link to one, and what was said in an old one.
fn meetings(export: &mut Export, root: &Root) {
    let at = |offset: i64| json!((FROZEN + offset) as f64);
    let plan = |id: &str, title: &str| {
        json!({
            "titleCiphertext": root.seal("1", "scheduledCall", id, title),
            "startsAt": at(3_600_000), "openLeadMinutes": 5.0, "inviteeUserIds": [],
            "inviteeRoleIds": [], "createdBy": "mira", "status": "scheduled",
            "createdAt": at(-9_000), "updatedAt": at(-8_000),
        })
    };
    let mut next = plan("sc1", "Budget");
    next["descriptionCiphertext"] = root.seal("2", "scheduledCall", "sc1", "Bring notes").into();
    next["durationMinutes"] = 45.0.into();
    next["inviteeUserIds"] = json!(["sam", "deleted"]);
    next["inviteeRoleIds"] = json!(["r1", "@everyone", "long-gone"]);
    export.row("scheduledCalls", "sc1", next);
    let mut past = plan("sc2", "Review");
    past["channelId"] = "c3".into();
    past["startsAt"] = at(-9_000_000);
    past["status"] = "ended".into();
    past["endedAt"] = at(-7_000_000);
    past["callId"] = "call1".into();
    export.row("scheduledCalls", "sc2", past);
    let mut lost = plan("sc3", "Lost");
    lost["channelId"] = "deleted-channel".into();
    export.row("scheduledCalls", "sc3", lost);
    export.row(
        "scheduledCallWaiting",
        "sw1",
        json!({"scheduledCallId": "sc1", "userId": "sam", "status": "waiting"}),
    );

    let hash = |text: &str| crate::export::sha256(text.as_bytes());
    let link = json!({
        "tokenHash": hash(&guest_code()), "scheduledCallId": "sc1", "createdBy": "mira",
        "createdAt": at(-5_000), "expiresAt": at(7_000_000), "maxUses": 5.0, "uses": 1.0,
        "label": "Customer", "blockedClientHashes": [hash("browser-1")],
    });
    export.row("callGuestLinks", "gl1", link);
    let session = json!({"linkId": "gl1", "tokenHash": hash("ags_"), "status": "left"});
    export.row("callGuestSessions", "gs1", session);

    export.row(
        "transcriptionConfig",
        "tc1",
        json!({
            "modelId": "parakeet-tdt-0.6b-v3", "modelStatus": "ready", "provider": "openrouter",
            "baseUrl": "https://openrouter.ai/api/v1", "model": "", "summaryLanguage": "German",
            "apiKeyCiphertext": root.seal("2", "transcription.config", "tc1", "synthetic"),
            "retentionDays": 10.0, "allowPrivateEndpoint": false, "updatedAt": 4.0,
            "updatedBy": "owner",
        }),
    );
    let summary = r#"{"overview":"We met.","keyPoints":["a"],"decisions":[],"actionItems":[],
        "speakerHighlights":[],"language":"en"}"#;
    let transcript = json!({
        "callId": "call1", "channelId": "c3", "startedBy": "deleted", "startedAt": at(-8_900_000),
        "endedAt": at(-7_000_000), "status": "ended", "summaryStatus": "ready",
        "summaryCiphertext": root.seal("1", "transcription.summary", "ts1", summary),
        "titleCiphertext": root.seal("1", "transcription.title", "ts1", "Old review"),
        "titleSource": "user", "summaryModel": "m", "summaryAt": at(-6_900_000),
        "retentionExpiresAt": at(90_000_000), "segmentCount": 1.0, "lastSeq": 2.0,
    });
    export.row("transcriptionSessions", "ts1", transcript);
    // Still running when the old server was frozen.
    let running = json!({
        "callId": "call2", "startedBy": "mira", "startedAt": at(-60_000), "status": "active",
        "summaryStatus": "none", "segmentCount": 0.0, "lastSeq": 0.0,
    });
    export.row("transcriptionSessions", "ts2", running);
    for (id, session, start, text) in [
        ("seg1", "ts1", 2_000, "Goodbye."),
        ("seg2", "ts1", 1_000, "Hello."),
        ("seg3", "deleted-session", 0, "Nobody."),
    ] {
        let seal = |text: &str| root.seal("2", "transcription.segment", id, text);
        let row = json!({
            "sessionId": session, "seq": 1.0, "speakerKey": "user:mira",
            "speakerNameCiphertext": seal("Mira"), "textCiphertext": seal(text),
            "startMs": f64::from(start), "endMs": f64::from(start + 900), "confidence": 0.5,
        });
        export.row("transcriptSegments", id, row);
    }
}

/// The code of the link that someone has already sent to a guest.
pub fn guest_code() -> String {
    format!("agu_{}", "0123456789abcdef".repeat(4))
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
    license(&mut export, &root);
    personal(&mut export, &root);
    conversation(&mut export, &root);
    meetings(&mut export, &root);
    programs(&mut export, &root);
    boards(&mut export, &root);
    notes(&mut export, &root);
    keys(&mut export);
    export
}
