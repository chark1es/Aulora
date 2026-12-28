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
            "storageQuotaBytes": 5_368_709_120_f64, "maxUploadBytes": 52_428_800.0,
            "pushRelayEnabled": true, "pushRelayUrl": "https://push.example.test",
            "serverId": "ridgeline", "backupsEnabled": false, "authProviders": {"google": false, "github": true},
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
    conversation(&mut export, &root);
    keys(&mut export);
    export
}
