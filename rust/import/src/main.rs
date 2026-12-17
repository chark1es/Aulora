//! Isolated, fail-closed restore of the tagged Identity-100 logical export.
mod crypto;
mod policy;
mod verify;

use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction, query, query_scalar};
use std::{env, fs, path::Path};

const ISSUER: &str = "https://oidc.example.test";
const FIXTURE: &str = include_str!("../../m0c/fixture.sha256");

fn text<'a>(row: &'a V, name: &str) -> Result<&'a str> {
    row[name].as_str().context("missing string")
}

fn array<'a>(row: &'a V, name: &str) -> Result<&'a Vec<V>> {
    row[name].as_array().context("missing array")
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn validate(data: &V) -> Result<()> {
    let m = &data["manifest"];
    ensure!(
        m["version"] == 1
            && m["tag"] == "v1.9.1"
            && m["revision"] == "2eac65994ff083c7218125af9ad9dea2b892b382"
    );
    ensure!(
        m["fixture"] == FIXTURE.trim()
            && m["provider"] == json!({"name":"Ridgeline","issuer":ISSUER})
    );
    ensure!(array(data, "accounts")?.len() == 100 && array(data, "records")?.len() == 150);
    ensure!(m["externalObjects"] == 0);
    Ok(())
}

async fn account(db: &mut PgConnection, row: &V) -> Result<()> {
    let id = text(row, "id")?;
    let uid = text(row, "uid")?;
    let cred = &row["credential"];
    ensure!(cred["userId"] == uid);
    let (hash, issuer, subject) = match text(cred, "providerId")? {
        "credential" => (Some(text(cred, "password")?), None, None),
        "oidc" => (None, Some(ISSUER), Some(text(cred, "accountId")?)),
        _ => anyhow::bail!("unsupported credential"),
    };
    let roles: Vec<String> = serde_json::from_value(row["roles"].clone())?;
    query("INSERT INTO members(name,workspace) VALUES ($1,'identity')")
        .bind(uid)
        .execute(&mut *db)
        .await?;
    query("INSERT INTO identities VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(id)
        .bind(uid)
        .bind(text(row, "email")?)
        .bind(row["owner"].as_bool().context("owner")?)
        .bind(roles)
        .bind(hash)
        .bind(issuer)
        .bind(subject)
        .execute(&mut *db)
        .await?;
    protections(db, row, id, uid, hash.is_some()).await
}

async fn protections(
    db: &mut PgConnection,
    row: &V,
    id: &str,
    uid: &str,
    local: bool,
) -> Result<()> {
    let factor = &row["factor"];
    ensure!(row["enabled"] == !factor.is_null());
    if !factor.is_null() {
        ensure!(local && factor["verified"] == true && factor["userId"] == uid);
        ensure!(factor["failedVerificationCount"] == 0 && factor["lockedUntil"].is_null());
        query("INSERT INTO factors VALUES ($1,$2,$3,'preserved')")
            .bind(id)
            .bind(text(factor, "secret")?)
            .bind(text(factor, "backupCodes")?)
            .execute(&mut *db)
            .await?;
    }
    let ban = &row["ban"];
    if !ban.is_null() {
        ensure!(ban["userId"] == uid);
        query("INSERT INTO bans VALUES ($1,$2,$3,$4,$5)")
            .bind(id)
            .bind(text(ban, "actorId")?)
            .bind(text(ban, "reason")?)
            .bind(ban["at"].as_i64())
            .bind(serde_json::from_value::<Option<i64>>(
                ban["expiresAt"].clone(),
            )?)
            .execute(db)
            .await?;
    }
    Ok(())
}

async fn record(db: &mut PgConnection, row: &V) -> Result<()> {
    let data = &row["data"];
    let author = if row["kind"] == "files" {
        "uploaderId"
    } else {
        "authorId"
    };
    query("INSERT INTO sealed_records VALUES ($1,$2,$3,$4,$5,$6::jsonb)")
        .bind(text(row, "id")?)
        .bind(text(data, "_id")?)
        .bind(text(data, "channelId")?)
        .bind(text(data, author)?)
        .bind(text(row, "kind")?)
        .bind(data.to_string())
        .execute(db)
        .await?;
    Ok(())
}

async fn initialize(db: &mut PgConnection, data: &V, hash: &str) -> Result<()> {
    let empty: bool = query_scalar(
        "SELECT NOT EXISTS(SELECT FROM workspaces) AND NOT EXISTS(SELECT FROM sessions)",
    )
    .fetch_one(&mut *db)
    .await?;
    ensure!(empty, "restore requires isolation");
    query("INSERT INTO restore_checkpoint VALUES(true,$1,0)")
        .bind(hash)
        .execute(&mut *db)
        .await?;
    query("INSERT INTO workspaces VALUES ('identity')")
        .execute(&mut *db)
        .await?;
    for kind in ["roles", "categories", "channels", "channelMembers"] {
        let rows = array(&data["policy"], kind)?;
        ensure!(rows.len() <= 20);
        for row in rows {
            let id = text(row, "_id")?;
            if kind == "channels" {
                query("INSERT INTO channels VALUES($1,'identity')")
                    .bind(id)
                    .execute(&mut *db)
                    .await?;
            }
            query("INSERT INTO resource_policy VALUES($1,$2,$3::jsonb)")
                .bind(kind)
                .bind(id)
                .bind(row.to_string())
                .execute(&mut *db)
                .await?;
        }
    }
    Ok(())
}

async fn checkpoint(tx: &mut Transaction<'_, Postgres>, hash: &str, data: &V) -> Result<i32> {
    query("LOCK TABLE restore_checkpoint IN EXCLUSIVE MODE")
        .execute(&mut **tx)
        .await?;
    let saved: Option<(String, i32)> =
        sqlx::query_as("SELECT digest,cursor FROM restore_checkpoint")
            .fetch_optional(&mut **tx)
            .await?;
    if let Some((prior, pos)) = saved {
        ensure!(prior == hash, "changed export");
        return Ok(pos);
    }
    initialize(tx, data, hash).await?;
    Ok(0)
}

async fn restore(pool: &PgPool, hash: &str, data: &V, stop: i32, dir: &Path) -> Result<()> {
    let mut first = true;
    loop {
        let mut tx = pool.begin().await?;
        let pos = checkpoint(&mut tx, hash, data).await?;
        if first {
            println!("{}", json!({"start":pos}));
            first = false;
        }
        if pos >= stop {
            return Ok(());
        }
        let end = (pos + 10).min(stop);
        for i in pos..end {
            let result = if i < 100 {
                account(&mut tx, &data["accounts"][i as usize]).await
            } else {
                record(&mut tx, &data["records"][(i - 100) as usize]).await
            };
            if result.is_err() {
                fs::write(
                    dir.join("rejects.json"),
                    json!([{"index":i,"reason":"invalid row or constraint"}]).to_string(),
                )?;
                anyhow::bail!("rejected row {i}")
            }
        }
        query("UPDATE restore_checkpoint SET cursor=$1")
            .bind(end)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        println!("{}", json!({"committed":end}));
        if end == stop {
            return Ok(());
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mode = env::args().nth(1).context("interrupt, resume or verify")?;
    let dir = env::current_dir()?;
    let bytes = fs::read("export.json")?;
    let hash = digest(&bytes);
    println!("{}", json!({"input":hash,"mode":mode}));
    let manifest: V = serde_json::from_slice(&fs::read("manifest.json")?)?;
    ensure!(manifest["sha256"] == hash, "input digest mismatch");
    let data: V = serde_json::from_slice(&bytes)?;
    validate(&data)?;
    execute(&mode, &dir, &data, &hash).await
}

async fn execute(mode: &str, dir: &Path, data: &V, hash: &str) -> Result<()> {
    let pool = PgPool::connect(&env::var("DATABASE_URL")?).await?;
    aulora_server::migrate(&pool).await?;
    sqlx::raw_sql(include_str!("../schema.sql"))
        .execute(&pool)
        .await?;
    if mode == "verify" {
        return verify::run(&pool, data, hash).await;
    }
    ensure!(mode == "interrupt" || mode == "resume");
    if !dir.join("rejects.json").exists() {
        fs::write("rejects.json", "[]")?;
    }
    restore(
        &pool,
        hash,
        data,
        if mode == "interrupt" { 50 } else { 250 },
        dir,
    )
    .await
}
