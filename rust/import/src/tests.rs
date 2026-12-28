use super::*;
use sqlx::AssertSqlSafe;

fn export() -> V {
    let mut data = json!({
        "manifest": {
            "version": 1, "tag": "v1.9.1", "revision": "2eac65994ff083c7218125af9ad9dea2b892b382",
            "provider": {"name":"Ridgeline","issuer":ISSUER}, "externalObjects": 0,
            "counts": {
                "_components/betterAuth/user":1, "_components/betterAuth/account":1,
                "_components/betterAuth/twoFactor":1, "members":1, "memberRoles":1,
                "bans":1, "server.ownerIds":1, "roles":1, "channels":1, "categories":1,
                "channels.overrides":1, "categories.overrides":1, "channelMembers":1,
                "messages.attachmentIds":1, "messages.mentionUserIds":1,
                "messages.broadcastDirectUserIds":1, "messages.mentionChannelIds":1,
                "messages.mentionCategoryIds":1, "messages.replyParticipantIds":1,
                "messages":2, "messages.threadRootId":1, "files":1, "_storage":1
            }
        },
        "policy": {
            "roles":[{"_id":"r"}], "channelMembers":[{"_id":"m"}],
            "channels":[{"_id":"c","overrides":[{}]}],
            "categories":[{"_id":"g","overrides":[{}]}]
        },
        "accounts":[{"uid":"u","owner":true,"member":true,"credential":{},"factor":{},"roles":["r"],"bans":[{}]}],
        "records":[
            {"id":"body","kind":"bodies","data":{
                "_id":"m","attachmentIds":["f"],"mentionUserIds":["u"],
                "broadcastDirectUserIds":["u"],"mentionChannelIds":["c"],
                "mentionCategoryIds":["g"],"replyParticipantIds":["u"]
            }},
            {"id":"file","kind":"files","data":{"_id":"f","bytes":"YQ=="}},
            {"id":"response","kind":"bodies","data":{
                "_id":"response","threadRootId":"m","authorId":"u","attachmentIds":[],"mentionUserIds":[]
            }}
        ]
    });
    pin_arrays(&mut data);
    data
}

fn pin_arrays(data: &mut V) {
    let rows = data["records"].as_array().unwrap();
    data["manifest"]["recordArrays"] = json!(collections::inventory(rows).unwrap());
}

fn rehashed(data: &V) -> Result<V> {
    let bytes = serde_json::to_vec(data)?;
    let hash = digest(&bytes);
    let mut manifest = data["manifest"].clone();
    manifest["sha256"] = json!(hash);
    checked_payload(&bytes, &hash, manifest)
}

#[test]
fn truncated_collections_fail_with_recomputed_digest() -> Result<()> {
    let original = export();
    assert_eq!(total(&rehashed(&original)?)?, 4);
    for (path, replacement, table) in [
        ("/accounts", json!([]), "_components/betterAuth/user"),
        (
            "/accounts/0/credential",
            V::Null,
            "_components/betterAuth/account",
        ),
        (
            "/accounts/0/factor",
            V::Null,
            "_components/betterAuth/twoFactor",
        ),
        ("/accounts/0/bans", json!([]), "bans"),
        ("/accounts/0/member", json!(false), "members"),
        ("/accounts/0/owner", json!(false), "server.ownerIds"),
        ("/accounts/0/roles", json!([]), "memberRoles"),
        ("/policy/channelMembers", json!([]), "channelMembers"),
        ("/policy/roles", json!([]), "roles"),
        ("/policy/channels", json!([]), "channels"),
        ("/policy/categories", json!([]), "categories"),
        (
            "/policy/channels/0/overrides",
            json!([]),
            "channels.overrides",
        ),
        (
            "/policy/categories/0/overrides",
            json!([]),
            "categories.overrides",
        ),
        ("/records", json!([]), "messages"),
        (
            "/records",
            json!([{"kind":"bodies"},{"kind":"bodies"}]),
            "files",
        ),
        ("/records/1/data/bytes", V::Null, "_storage"),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).context("test path")? = replacement;
        let error = rehashed(&changed).unwrap_err();
        assert_eq!(error.to_string(), format!("inventory mismatch for {table}"));
    }
    Ok(())
}

fn empty_export() -> V {
    let mut data = export();
    data["accounts"] = json!([]);
    data["records"] = json!([]);
    data["policy"] = json!({
        "roles":[], "channels":[{"_id":"c","overrides":[]}], "categories":[], "channelMembers":[]
    });
    data["manifest"]["counts"] = json!({"channels":1,"roles":0});
    pin_arrays(&mut data);
    data
}

#[test]
fn inventory_follows_export_sizes() -> Result<()> {
    let mut data = empty_export();
    assert_eq!(total(&rehashed(&data)?)?, 0);
    data["policy"]["roles"] = V::Null;
    assert!(validate(&data).is_err());
    Ok(())
}

#[tokio::test]
async fn empty_restore_commits_policy_and_resumes() -> Result<()> {
    let Ok(url) = env::var("M0B_TEST_DATABASE_URL") else {
        return Ok(());
    };
    let admin = PgPool::connect(&url).await?;
    let schema = format!("restore_test_{}", std::process::id());
    query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await?;
    let options = url
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .options([("search_path", schema.as_str())]);
    let db = PgPool::connect_with(options).await?;
    aulora_server::migrate(&db).await?;
    sqlx::raw_sql(include_str!("../schema.sql"))
        .execute(&db)
        .await?;
    let data = rehashed(&empty_export())?;
    let hash = digest(&serde_json::to_vec(&data)?);
    for _ in 0..2 {
        restore(&db, &hash, &data, total(&data)?, Path::new(".")).await?;
        let initialized: bool = query_scalar(
            "SELECT digest=$1 AND cursor=0 AND (SELECT count(*) FROM workspaces)=1
             AND (SELECT count(*) FROM channels)=1 AND (SELECT count(*) FROM resource_policy)=1
             FROM restore_checkpoint",
        )
        .bind(&hash)
        .fetch_one(&db)
        .await?;
        assert!(initialized);
    }
    db.close().await;
    query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await?;
    Ok(())
}

#[test]
fn rehashed_message_array_truncations_fail() {
    for field in [
        "attachmentIds",
        "mentionUserIds",
        "broadcastDirectUserIds",
        "mentionChannelIds",
        "mentionCategoryIds",
        "replyParticipantIds",
    ] {
        let mut data = export();
        data["records"][0]["data"][field] = json!([]);
        assert_eq!(
            rehashed(&data).unwrap_err().to_string(),
            format!("inventory mismatch for messages.{field}")
        );
        data["records"][0]["data"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(rehashed(&data).is_err());
    }
}

#[test]
fn equal_counts_cannot_move_an_attachment() -> Result<()> {
    let mut data = export();
    let second = json!({"id":"other","kind":"bodies","data":{
        "_id":"m2","attachmentIds":[],"mentionUserIds":[]
    }});
    data["records"].as_array_mut().unwrap().push(second);
    data["manifest"]["counts"]["messages"] = json!(3);
    pin_arrays(&mut data);
    rehashed(&data)?;
    data["records"][0]["data"]["attachmentIds"] = json!([]);
    data["records"][3]["data"]["attachmentIds"] = json!(["f"]);
    assert_eq!(
        rehashed(&data).unwrap_err().to_string(),
        "record array mismatch"
    );
    data["records"][3]["data"]["attachmentIds"] = json!(["missing"]);
    assert_eq!(
        rehashed(&data).unwrap_err().to_string(),
        "unknown attachment"
    );
    Ok(())
}

#[test]
fn optional_arrays_may_be_absent_but_must_match_the_source() -> Result<()> {
    let mut data = export();
    let row = data["records"][0]["data"].as_object_mut().unwrap();
    row.remove("replyParticipantIds");
    data["manifest"]["counts"]["messages.replyParticipantIds"] = json!(0);
    pin_arrays(&mut data);
    rehashed(&data)?;
    for value in [json!([]), V::Null, json!([42])] {
        data["records"][0]["data"]["replyParticipantIds"] = value;
        assert!(rehashed(&data).is_err());
    }
    Ok(())
}

fn history() -> V {
    let mut data = export();
    for name in ["second", "third"] {
        data["records"].as_array_mut().unwrap().push(json!({
            "id":name, "kind":"bodies",
            "data":{"_id":name, "attachmentIds":[], "mentionUserIds":[]}
        }));
    }
    data["manifest"]["counts"]["messages"] = json!(4);
    data["records"][0]["data"]["authorId"] = json!("u");
    for (field, value) in [
        ("replyToId", json!("second")),
        ("threadRootId", json!("second")),
        ("systemTargetId", json!("second")),
        ("deletedAt", json!(10)),
        ("editedAt", json!(9)),
        ("pinnedAt", json!(8)),
    ] {
        data["records"][0]["data"][field] = value;
        data["manifest"]["counts"][format!("messages.{field}")] =
            json!(if field == "threadRootId" { 2 } else { 1 });
    }
    pin_arrays(&mut data);
    data
}

#[test]
fn rehashed_messages_cannot_lose_or_change_scalars() -> Result<()> {
    let original = history();
    rehashed(&original)?;
    for name in [
        "replyToId",
        "threadRootId",
        "systemTargetId",
        "deletedAt",
        "editedAt",
        "pinnedAt",
    ] {
        let mut data = original.clone();
        data["records"][0]["data"]
            .as_object_mut()
            .unwrap()
            .remove(name);
        assert_eq!(
            rehashed(&data).unwrap_err().to_string(),
            format!("inventory mismatch for messages.{name}")
        );
        let id = name.ends_with("Id");
        data["records"][0]["data"][name] = if id { json!("third") } else { json!(100) };
        assert_eq!(
            rehashed(&data).unwrap_err().to_string(),
            "record array mismatch"
        );
        for invalid in [
            json!("missing"),
            json!("f"),
            json!("m"),
            V::Null,
            json!(-1),
            json!(1.5),
        ] {
            data["records"][0]["data"][name] = invalid;
            assert!(collections::inventory(array(&data, "records")?).is_err());
        }
    }
    Ok(())
}

#[test]
fn rehashed_orphans_and_nonparticipants_fail() {
    for field in [
        "mentionUserIds",
        "broadcastDirectUserIds",
        "replyParticipantIds",
        "mentionChannelIds",
        "mentionCategoryIds",
    ] {
        let mut data = export();
        data["records"][0]["data"][field] = json!(["unknown"]);
        pin_arrays(&mut data);
        assert!(rehashed(&data).is_err(), "{field}");
    }
    let mut data = export();
    data["records"][2]["data"]["authorId"] = json!("someone-else");
    pin_arrays(&mut data);
    assert_eq!(
        rehashed(&data).unwrap_err().to_string(),
        "invalid thread participant"
    );
}
