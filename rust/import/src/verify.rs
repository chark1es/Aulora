use super::*;

const USERS: &str = "SELECT (to_jsonb(i) || jsonb_build_object('factor',to_jsonb(f),
    'member', m.name IS NOT NULL, 'bans', COALESCE((SELECT jsonb_agg(jsonb_build_object(
    '_id',b.source_id,'actorId',b.actor,'reason',b.reason,'at',b.issued,'expiresAt',b.expires)
    ORDER BY b.source_id COLLATE \"C\") FROM bans b WHERE b.account=i.id),'[]')))::text
    FROM identities i LEFT JOIN factors f ON f.account=i.id
    LEFT JOIN members m ON m.name=i.uid ORDER BY i.id";

async fn counts(pool: &PgPool, hash: &str, expected: i32) -> Result<V> {
    let complete: bool = query_scalar("SELECT digest=$1 AND cursor=$2 FROM restore_checkpoint")
        .bind(hash)
        .bind(expected)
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
    for name in ["id", "email", "owner", "uid", "roles", "member"] {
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
    check_factor(row, source, keys, proof, ms)?;
    let bans = check_bans(row, source)?;
    Ok(json!({
        "id":id,
        "email":row["email"],
        "owner":row["owner"],
        "issuer":row["issuer"],
        "subject":row["subject"],
        "roles":row["roles"],
        "bans":bans,
        "member":row["member"],
        "totp":row["factor_state"]=="verified",
        "source_legacy":!source["factor"].is_null() && source["factor"]["verified"].is_null(),
        "factorState":row["factor_state"],
        "failures":row["factor"]["failures"],
        "lockedUntil":row["factor"]["locked_until"],
        "recovery":row["factor"]["recovery"],
        "passwordVerified":!row["password_hash"].is_null()
    }))
}

fn check_factor(row: &V, source: &V, keys: &V, proof: &V, ms: u64) -> Result<()> {
    let factor = &row["factor"];
    let p = protections::protection(source)?;
    ensure!(row["factor_state"] == p.state && factor.is_null() == source["factor"].is_null());
    if !factor.is_null() {
        ensure!(
            factor["failures"] == p.failures && factor["locked_until"] == json!(p.locked_until)
        );
        ensure!(
            factor["secret"] == source["factor"]["secret"]
                && factor["backup_codes"] == source["factor"]["backupCodes"]
        );
        ensure!(factor["recovery"] == "preserved");
        crypto::factor(keys, proof, factor, ms)?;
    }
    Ok(())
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

async fn records(pool: &PgPool, keys: &V) -> Result<(V, V, String)> {
    let mut files = json!({});
    let mut results = json!({});
    let mut restored = Vec::new();
    let rows: Vec<(String, String, String, String)> =
        sqlx::query_as("SELECT id,source_id,kind,envelope::text FROM sealed_records ORDER BY id")
            .fetch_all(pool)
            .await?;
    for (id, source, kind, row) in rows {
        let item: V = serde_json::from_str(&row)?;
        results[&id] = crypto::open(keys, &item)?;
        ensure!(item["_id"] == source, "wrong restored source ID");
        restored.push(json!({"id":id, "kind":kind, "data":item}));
        if kind == "files" {
            files[id] = item;
        }
    }
    Ok((results, files, collections::inventory(&restored)?))
}

pub async fn run(pool: &PgPool, data: &V, hash: &str) -> Result<()> {
    let counts = counts(pool, hash, total(data)?).await?;
    let keys: V = serde_json::from_slice(&fs::read("keys.json")?)?;
    let cases: V = serde_json::from_slice(&fs::read("cases.json")?)?;
    let ms = cases["clock"].as_u64().context("clock")?;
    let (comparisons, users) = users(pool, data, &keys, ms).await?;
    let (digests, files, arrays) = records(pool, &keys).await?;
    ensure!(
        arrays == data["manifest"]["recordArrays"],
        "restored record array mismatch"
    );
    let policy = policy::decisions(pool, &users, &files, &cases).await?;
    let report = json!({"recordArrays":arrays,"counts":counts,"accounts":comparisons,"digests":digests,"policy":policy,"clock":ms});
    fs::write("verified.json", serde_json::to_vec(&report)?)?;
    Ok(())
}

async fn users(pool: &PgPool, data: &V, keys: &V, ms: u64) -> Result<(Vec<V>, V)> {
    let admin: String = query_scalar(
        "SELECT id FROM resource_policy WHERE kind='roles' AND data->>'name'='administrator'",
    )
    .fetch_one(pool)
    .await?;
    let mut comparisons = vec![];
    let mut users = json!({});
    for (index, row) in query_scalar::<_, String>(USERS)
        .fetch_all(pool)
        .await?
        .iter()
        .enumerate()
    {
        let value: V = serde_json::from_str(row)?;
        let mut comparison = check_user(&value, &data["accounts"][index], keys, ms)?;
        // Keep the generated document ID for policy checks, report a stable fixture name.
        for role in comparison["roles"].as_array_mut().context("roles")? {
            if *role == admin {
                *role = json!("administrator");
            }
        }
        comparisons.push(comparison);
        let id = text(&value, "id")?.to_owned();
        if value["factor_state"] == "verified" {
            check_recovery(pool, &id, keys).await?;
        }
        users[id] = value;
    }
    Ok((comparisons, users))
}

fn check_bans(row: &V, source: &V) -> Result<Vec<V>> {
    let bans = array(row, "bans")?;
    let expected = array(source, "bans")?;
    ensure!(bans.len() == expected.len());
    let mut results = vec![];
    for (ban, original) in bans.iter().zip(expected) {
        for name in ["_id", "actorId", "at", "expiresAt", "reason"] {
            ensure!(ban[name] == original[name]);
        }
        results.push(json!({"at":ban["at"],"expiresAt":ban["expiresAt"],"reason":ban["reason"]}));
    }
    Ok(results)
}
