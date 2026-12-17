use super::*;

fn export() -> V {
    json!({
        "manifest": {
            "version": 1, "tag": "v1.9.1", "revision": "2eac65994ff083c7218125af9ad9dea2b892b382",
            "provider": {"name":"Ridgeline","issuer":ISSUER}, "externalObjects": 0,
            "counts": {
                "_components/betterAuth/user":1, "_components/betterAuth/account":1,
                "_components/betterAuth/twoFactor":1, "members":1, "memberRoles":1,
                "bans":1, "server.ownerIds":1, "roles":1, "channels":1, "categories":1,
                "channels.overrides":1, "categories.overrides":1, "channelMembers":1,
                "messages":1, "files":1, "_storage":1
            }
        },
        "policy": {
            "roles":[{"_id":"r"}], "channelMembers":[{"_id":"m"}],
            "channels":[{"_id":"c","overrides":[{}]}],
            "categories":[{"_id":"g","overrides":[{}]}]
        },
        "accounts":[{"owner":true,"member":true,"credential":{},"factor":{},"roles":["r"],"bans":[{}]}],
        "records":[{"kind":"bodies"},{"kind":"files","data":{"bytes":"YQ=="}}]
    })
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
    assert_eq!(total(&rehashed(&original)?)?, 3);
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
        ("/records", json!([{"kind":"bodies"}]), "files"),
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
    query(&format!("CREATE SCHEMA {schema}"))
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
    query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&admin)
        .await?;
    Ok(())
}
