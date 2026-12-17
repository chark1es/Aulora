use super::*;

const USERS: &str = "SELECT (to_jsonb(i) || jsonb_build_object('factor',to_jsonb(f),'ban',
    CASE WHEN b.account IS NULL THEN NULL ELSE jsonb_build_object('actor',b.actor,
    'reason',b.reason,'at',b.issued,'expiresAt',b.expires) END))::text
    FROM identities i LEFT JOIN factors f ON f.account=i.id
    LEFT JOIN bans b ON b.account=i.id ORDER BY i.id";

async fn counts(pool: &PgPool, hash: &str) -> Result<V> {
    let complete: bool = query_scalar("SELECT digest=$1 AND cursor=250 FROM restore_checkpoint")
        .bind(hash)
        .fetch_one(pool)
        .await?;
    ensure!(complete);
    let sql = "SELECT json_build_object('sessions',(SELECT count(*) FROM sessions),
        'members',(SELECT count(*) FROM members),'identities',(SELECT count(*) FROM identities),
        'owners',(SELECT count(*) FROM identities WHERE owner),
        'local',(SELECT count(*) FROM identities WHERE password_hash IS NOT NULL),
        'linked',(SELECT count(*) FROM identities WHERE issuer IS NOT NULL),
        'bans',(SELECT count(*) FROM bans),'factors',(SELECT count(*) FROM factors),
        'bodies',(SELECT count(*) FROM sealed_records WHERE kind='bodies'),
        'files',(SELECT count(*) FROM sealed_records WHERE kind='files'),
        'duplicates',(SELECT count(*)-count(DISTINCT uid) FROM identities)
                    +(SELECT count(*)-count(DISTINCT source_id) FROM sealed_records))::text";
    let value: V = serde_json::from_str(&query_scalar::<_, String>(sql).fetch_one(pool).await?)?;
    ensure!(value["sessions"] == 0 && value["duplicates"] == 0);
    Ok(value)
}

fn check_user(row: &V, source: &V, keys: &V, ms: u64) -> Result<V> {
    let id = text(row, "id")?;
    for name in ["id", "email", "owner", "uid", "roles"] {
        ensure!(row[name] == source[name], "identity mismatch")
    }
    let proof = &keys[id];
    if row["issuer"].is_null() {
        ensure!(
            crypto::password(text(row, "password_hash")?, text(proof, "password")?)?,
            "invalid password"
        );
    } else {
        ensure!(row["issuer"] == ISSUER && row["subject"] == source["credential"]["accountId"]);
    }
    let factor = &row["factor"];
    ensure!(source["enabled"] == !factor.is_null());
    if !factor.is_null() {
        crypto::factor(keys, proof, factor, ms)?;
        ensure!(factor["recovery"] == "preserved");
    }
    let mut ban = row["ban"].clone();
    if !ban.is_null() {
        ensure!(ban["actor"] == source["ban"]["actorId"]);
        ban.as_object_mut().unwrap().remove("actor");
        for name in ["at", "expiresAt", "reason"] {
            ensure!(ban[name] == source["ban"][name]);
        }
    }
    Ok(
        json!({"id":id,"email":row["email"],"owner":row["owner"],"issuer":row["issuer"],
        "subject":row["subject"],"roles":row["roles"],"ban":ban,"totp":!factor.is_null(),
        "recovery":factor["recovery"],"passwordVerified":!row["password_hash"].is_null()}),
    )
}

async fn check_recovery(pool: &PgPool, id: &str, keys: &V) -> Result<()> {
    let mut tx = pool.begin().await?;
    let auth = text(keys, "auth")?;
    for (which, expected) in [("spent", false), ("unused", true), ("unused", false)] {
        let result = crypto::redeem(&mut tx, id, auth, text(&keys[id], which)?).await?;
        ensure!(result == expected, "single-use recovery mismatch");
    }
    // Leave restored recovery state intact after the destructive probe.
    tx.rollback().await?;
    Ok(())
}

async fn records(pool: &PgPool, keys: &V) -> Result<(V, V)> {
    let mut files = json!({});
    let mut results = json!({});
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id,envelope::text FROM sealed_records ORDER BY id")
            .fetch_all(pool)
            .await?;
    for (id, row) in rows {
        let item: V = serde_json::from_str(&row)?;
        results[&id] = crypto::open(keys, &item)?;
        if id.starts_with("file") {
            files[id] = item;
        }
    }
    Ok((results, files))
}

pub async fn run(pool: &PgPool, data: &V, hash: &str) -> Result<()> {
    let counts = counts(pool, hash).await?;
    let keys: V = serde_json::from_slice(&fs::read("keys.json")?)?;
    let cases: V = serde_json::from_slice(&fs::read("cases.json")?)?;
    let ms = cases["clock"].as_u64().context("clock")?;
    let (comparisons, users) = users(pool, data, &keys, ms).await?;
    let (digests, files) = records(pool, &keys).await?;
    let policy = policy::decisions(pool, &users, &files, &cases).await?;
    let report = json!({"counts":counts,"accounts":comparisons,"digests":digests,"policy":policy,"clock":ms});
    fs::write("verified.json", serde_json::to_vec(&report)?)?;
    Ok(())
}

async fn users(pool: &PgPool, data: &V, keys: &V, ms: u64) -> Result<(Vec<V>, V)> {
    let mut comparisons = vec![];
    let mut users = json!({});
    for (index, row) in query_scalar::<_, String>(USERS)
        .fetch_all(pool)
        .await?
        .iter()
        .enumerate()
    {
        let value: V = serde_json::from_str(row)?;
        comparisons.push(check_user(&value, &data["accounts"][index], keys, ms)?);
        let id = text(&value, "id")?.to_owned();
        if !value["factor"].is_null() {
            check_recovery(pool, &id, keys).await?;
        }
        users[id] = value;
    }
    Ok((comparisons, users))
}
