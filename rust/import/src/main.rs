//! Isolated, fail-closed restore of the tagged Identity-100 logical export.
mod collections;
mod crypto;
mod policy;
mod protections;
#[cfg(test)]
mod tests;
mod verify;

use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Postgres, Transaction, query, query_scalar};
use std::{env, fs, path::Path};

const ISSUER: &str = "https://oidc.example.test";
const POLICY: [&str; 4] = ["roles", "categories", "channels", "channelMembers"];

fn text<'a>(row: &'a V, name: &str) -> Result<&'a str> {
    row[name].as_str().context("missing string")
}

fn array<'a>(row: &'a V, name: &str) -> Result<&'a Vec<V>> {
    row[name].as_array().context("missing array")
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn check_count(counts: &V, table: &str, actual: usize) -> Result<()> {
    // Empty tables are omitted from the snapshot inventory.
    let expected = counts.get(table).map_or(Some(0), V::as_u64);
    ensure!(
        expected == Some(actual as u64),
        "inventory mismatch for {table}"
    );
    Ok(())
}

fn total(data: &V) -> Result<i32> {
    Ok((array(data, "accounts")?.len() + array(data, "records")?.len()).try_into()?)
}

fn nested(rows: &[V], field: &str) -> Result<usize> {
    rows.iter()
        .try_fold(0, |sum, row| Ok(sum + array(row, field)?.len()))
}

fn identities(counts: &V, rows: &[V]) -> Result<()> {
    check_count(counts, "_components/betterAuth/user", rows.len())?;
    let objects = |key: &str| rows.iter().filter(|row| row[key].is_object()).count();
    let flags = |key: &str| rows.iter().filter(|row| row[key] == true).count();
    check_count(
        counts,
        "_components/betterAuth/account",
        objects("credential"),
    )?;
    check_count(
        counts,
        "_components/betterAuth/twoFactor",
        objects("factor"),
    )?;
    check_count(counts, "server.ownerIds", flags("owner"))?;
    check_count(counts, "members", flags("member"))?;
    check_count(counts, "memberRoles", nested(rows, "roles")?)?;
    check_count(counts, "bans", nested(rows, "bans")?)
}

fn records(counts: &V, rows: &[V]) -> Result<()> {
    let bodies = rows.iter().filter(|r| r["kind"] == "bodies").count();
    let files = rows.iter().filter(|r| r["kind"] == "files").count();
    ensure!(bodies + files == rows.len(), "unknown record kind");
    check_count(counts, "messages", bodies)?;
    check_count(counts, "files", files)?;
    let stored = rows
        .iter()
        .filter(|r| r["kind"] == "files" && r["data"]["bytes"].is_string())
        .count();
    check_count(counts, "_storage", stored)
}

fn validate(data: &V) -> Result<()> {
    let m = &data["manifest"];
    ensure!(
        m["version"] == 1
            && m["tag"] == "v1.9.1"
            && m["revision"] == "2eac65994ff083c7218125af9ad9dea2b892b382"
    );
    ensure!(m["provider"] == json!({"name":"Ridgeline","issuer":ISSUER}));
    let counts = &m["counts"];
    ensure!(counts.is_object());
    identities(counts, array(data, "accounts")?)?;
    let rows = array(data, "records")?;
    records(counts, rows)?;
    collections::validate(m, rows)?;
    for kind in POLICY {
        let rows = array(&data["policy"], kind)?;
        check_count(counts, kind, rows.len())?;
        if matches!(kind, "categories" | "channels") {
            check_count(
                counts,
                &format!("{kind}.overrides"),
                nested(rows, "overrides")?,
            )?;
        }
    }
    collections::references(data, rows)?;
    ensure!(m["externalObjects"] == 0);
    Ok(())
}

async fn membership(db: &mut PgConnection, row: &V) -> Result<()> {
    if row["member"].as_bool().context("membership")? {
        query("INSERT INTO members(name,workspace) VALUES ($1,'identity')")
            .bind(text(row, "uid")?)
            .execute(&mut *db)
            .await?;
    } else {
        ensure!(array(row, "roles")?.is_empty());
    }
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
    let protection = protections::protection(row)?;
    membership(db, row).await?;
    query("INSERT INTO identities VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(id)
        .bind(uid)
        .bind(text(row, "email")?)
        .bind(row["owner"].as_bool().context("owner")?)
        .bind(roles)
        .bind(hash)
        .bind(issuer)
        .bind(subject)
        .bind(protection.state)
        .execute(&mut *db)
        .await?;
    protections::store(db, row, protection).await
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
    for kind in POLICY {
        for row in array(&data["policy"], kind)? {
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
    let accounts = array(data, "accounts")?;
    let mut first = true;
    loop {
        let mut tx = pool.begin().await?;
        let pos = checkpoint(&mut tx, hash, data).await?;
        if first {
            println!("{}", json!({"start":pos}));
            first = false;
        }
        if pos >= stop {
            tx.commit().await?;
            return Ok(());
        }
        let end = (pos + 10).min(stop);
        for i in pos..end {
            let result = if let Some(row) = accounts.get(i as usize) {
                account(&mut tx, row).await
            } else {
                record(&mut tx, &data["records"][i as usize - accounts.len()]).await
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
    let manifest = serde_json::from_slice(&fs::read("manifest.json")?)?;
    let data = checked_payload(&bytes, &hash, manifest)?;
    execute(&mode, &dir, &data, &hash).await
}

fn checked_payload(bytes: &[u8], hash: &str, mut manifest: V) -> Result<V> {
    ensure!(manifest["sha256"] == hash, "input digest mismatch");
    let data: V = serde_json::from_slice(bytes)?;
    manifest
        .as_object_mut()
        .context("manifest")?
        .remove("sha256");
    ensure!(manifest == data["manifest"], "inconsistent manifest");
    validate(&data)?;
    Ok(data)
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
    let end = total(data)?;
    let stop = if mode == "interrupt" {
        end.min(50)
    } else {
        end
    };
    restore(&pool, hash, data, stop, dir).await
}
