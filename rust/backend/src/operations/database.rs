//! Database roles, and running Postgres's own tools.
use super::replaced::{BEFORE, FAILED, beside, set_aside};
use crate::{
    Env,
    installation::{Schema, schema},
    migrations_of, modules, prepare_database, stopping,
};
use anyhow::{Context, bail, ensure};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use std::time::Duration;
use url::Url;

/// How long Postgres may take to come up.
const PATIENCE: Duration = Duration::from_secs(90);

/// A connection string, taken apart for programs that must not get a password
/// as an argument.
#[derive(Clone)]
pub(super) struct Connection {
    url: Url,
    pub user: String,
    password: String,
    pub database: String,
}

fn decode(text: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let digits = [bytes.next()?, bytes.next()?];
                u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
            }
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

impl Connection {
    pub fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text).ok()?;
        let database = decode(url.path().strip_prefix('/')?)?;
        let valid = matches!(url.scheme(), "postgres" | "postgresql")
            && url.host_str().is_some()
            && !database.is_empty();
        Some(Self {
            user: decode(url.username())?,
            password: decode(url.password().unwrap_or_default())?,
            database,
            url,
        })
        .filter(|connection| valid && !connection.user.is_empty())
    }

    pub fn from_env(env: &Env, name: &str) -> anyhow::Result<Self> {
        let text = env.get(name).with_context(|| format!("set {name}"))?;
        // The value holds a password, so the message doesn't repeat it.
        Self::parse(text).with_context(|| format!("{name} isn't a valid Postgres address"))
    }

    /// The same server and account with another database.
    pub fn with_database(&self, name: &str) -> Self {
        let mut other = self.clone();
        other.url.set_path(&format!("/{name}"));
        other.database = name.into();
        other
    }

    pub async fn pool(&self) -> anyhow::Result<PgPool> {
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .connect(self.url.as_str())
            .await
            .with_context(|| {
                format!(
                    "Postgres refused {} on the database {}. If its password was changed in the \
                     settings, run auloractl install",
                    self.user, self.database
                )
            })
    }

    /// Like [`pool`](Self::pool), and waits while Postgres starts.
    async fn patient(&self) -> anyhow::Result<PgPool> {
        let until = tokio::time::Instant::now() + PATIENCE;
        loop {
            match self.pool().await {
                Err(_) if tokio::time::Instant::now() < until => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                result => return result,
            }
        }
    }

    /// Runs `pg_dump` or `pg_restore` against this database.
    pub async fn tool(&self, program: &str, args: &[&str]) -> anyhow::Result<()> {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .env("PGHOST", self.url.host_str().unwrap_or_default())
            .env("PGPORT", self.url.port().unwrap_or(5432).to_string())
            .env("PGUSER", &self.user)
            .env("PGPASSWORD", &self.password)
            .env("PGDATABASE", &self.database)
            .kill_on_drop(true);
        for (key, value) in self.url.query_pairs() {
            if key == "sslmode" {
                command.env("PGSSLMODE", value.as_ref());
            }
        }
        let status = command
            .status()
            .await
            .with_context(|| format!("{program} isn't in this image"))?;
        ensure!(status.success(), "{program} failed, see its message above");
        Ok(())
    }
}

/// Runs one statement whose names and values Postgres itself quotes.
pub(super) async fn quoted(pool: &PgPool, template: &str, values: &[&str]) -> anyhow::Result<()> {
    quoted_in(&mut *pool.acquire().await?, template, values).await
}

/// The same in a transaction.
pub(super) async fn quoted_in(
    db: &mut PgConnection,
    template: &str,
    values: &[&str],
) -> anyhow::Result<()> {
    let sql: String = sqlx::query_scalar("SELECT format($1::text, VARIADIC $2::text[])")
        .bind(template)
        .bind(values)
        .fetch_one(&mut *db)
        .await?;
    sqlx::raw_sql(AssertSqlSafe(sql)).execute(db).await?;
    Ok(())
}

async fn exists(pool: &PgPool, sql: &'static str, name: &str) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(sql).bind(name).fetch_one(pool).await?)
}

pub(super) async fn database_exists(admin: &PgPool, name: &str) -> anyhow::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)";
    exists(admin, sql, name).await
}

/// The accounts of one installation.
pub(super) struct Accounts {
    /// Creates the others. Only bundled databases have one.
    pub admin: Option<Connection>,
    pub owner: Connection,
    pub server: Connection,
    pub backup: Option<Connection>,
}

impl Accounts {
    pub fn from_env(env: &Env) -> anyhow::Result<Self> {
        let maybe = |name: &str| {
            env.get(name)
                .map(|_| Connection::from_env(env, name))
                .transpose()
        };
        let accounts = Self {
            admin: maybe("AULORA_ADMIN_DATABASE_URL")?,
            owner: Connection::from_env(env, "AULORA_MIGRATION_DATABASE_URL")?,
            server: Connection::from_env(env, "DATABASE_URL")?,
            backup: maybe("AULORA_BACKUP_DATABASE_URL")?,
        };
        let mut users = vec![&accounts.owner.user, &accounts.server.user];
        users.extend(accounts.backup.as_ref().map(|c| &c.user));
        users.extend(accounts.admin.as_ref().map(|c| &c.user));
        users.sort();
        let count = users.len();
        users.dedup();
        ensure!(
            users.len() == count,
            "every database address needs a role of its own"
        );
        ensure!(
            accounts.server.database.len() <= 63,
            "the name of the database is longer than the 63 bytes that Postgres keeps of it"
        );
        ensure!(
            accounts.owner.database == accounts.server.database,
            "AULORA_MIGRATION_DATABASE_URL and DATABASE_URL name different databases"
        );
        Ok(accounts)
    }

    pub fn admin(&self) -> anyhow::Result<&Connection> {
        self.admin.as_ref().context(
            "set AULORA_ADMIN_DATABASE_URL to a role that may create databases. The bundled \
                 Postgres has one by itself, unless .env has an empty line with that name. Then \
                 remove the line",
        )
    }

    /// Creates or repairs the roles. Running it again changes passwords.
    async fn roles(&self, admin: &PgPool) -> anyhow::Result<()> {
        // One connection, because the setting below belongs to a session.
        let mut db = admin.acquire().await?;
        // A failed statement would otherwise put its password into the log.
        sqlx::raw_sql("SET log_min_error_statement = panic; SET log_statement = 'none'")
            .execute(&mut *db)
            .await?;
        let accounts = [Some(&self.owner), Some(&self.server), self.backup.as_ref()];
        for account in accounts.into_iter().flatten() {
            let known: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
                    .bind(&account.user)
                    .fetch_one(&mut *db)
                    .await?;
            ensure!(
                !account.password.is_empty(),
                "{} has no password",
                account.user
            );
            let sql: String = sqlx::query_scalar(
                "SELECT format($1::text || ' ROLE %I LOGIN PASSWORD %L NOSUPERUSER NOCREATEDB
                    NOCREATEROLE NOREPLICATION NOBYPASSRLS', $2::text, $3::text)",
            )
            .bind(if known { "ALTER" } else { "CREATE" })
            .bind(&account.user)
            .bind(&account.password)
            .fetch_one(&mut *db)
            .await?;
            // Postgres quoted the name and the password.
            sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *db).await?;
        }
        // Whatever someone granted by hand, the server is a member of nothing.
        let groups: Vec<String> = sqlx::query_scalar(
            "SELECT format('REVOKE %I FROM %I', g.rolname, m.rolname) FROM pg_auth_members a
             JOIN pg_roles g ON g.oid = a.roleid JOIN pg_roles m ON m.oid = a.member
             WHERE m.rolname = $1",
        )
        .bind(&self.server.user)
        .fetch_all(&mut *db)
        .await?;
        for sql in groups {
            // Here too.
            sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *db).await?;
        }
        drop(db);
        if let Some(backup) = &self.backup {
            quoted(admin, "GRANT pg_read_all_data TO %I", &[&backup.user]).await?;
        }
        Ok(())
    }

    /// Makes an empty database that only these roles can enter.
    pub async fn create(&self, admin: &PgPool, name: &str) -> anyhow::Result<()> {
        quoted(
            admin,
            "CREATE DATABASE %I OWNER %I",
            &[name, &self.owner.user],
        )
        .await?;
        self.close(admin, name).await
    }

    async fn close(&self, admin: &PgPool, name: &str) -> anyhow::Result<()> {
        quoted(admin, "REVOKE ALL ON DATABASE %I FROM PUBLIC", &[name]).await?;
        let users = [Some(&self.server), self.backup.as_ref()];
        for account in users.into_iter().flatten() {
            let values = [name, account.user.as_str()];
            quoted(admin, "GRANT CONNECT ON DATABASE %I TO %I", &values).await?;
        }
        Ok(())
    }

    /// Migrates one database and sets everyone's rights in it.
    pub async fn prepare(&self, name: &str) -> anyhow::Result<()> {
        let owner = self.owner.with_database(name).pool().await?;
        let server = self.server.with_database(name).pool().await?;
        // On Coolify nothing else says it: there somebody goes back by typing the old version.
        if let Schema::Ahead(version) = schema(&owner, &migrations_of(modules())?).await? {
            bail!(
                "the database was changed by a newer version (migration {version}). Install that \
                 one again, or restore a backup from before the update with this one"
            );
        }
        prepare_database(&owner, &server, modules()).await?;
        if let Some(backup) = &self.backup {
            let sql = "GRANT SELECT, INSERT, UPDATE ON backup_runs TO %I";
            quoted(&owner, sql, &[&backup.user]).await?;
            // Only a backup reads every file, so only it sees that one is there again.
            let sql = "GRANT SELECT, DELETE ON objects_given_up TO %I";
            quoted(&owner, sql, &[&backup.user]).await?;
        }
        stopping::close(&server).await;
        stopping::close(&owner).await;
        Ok(())
    }
}

/// `aulora setup-database`: roles, database, migrations, rights. It changes
/// nothing when everything is in place, so it runs before every start.
pub(super) async fn setup(env: &Env) -> anyhow::Result<()> {
    let accounts = Accounts::from_env(env)?;
    let name = accounts.server.database.clone();
    if let Some(connection) = &accounts.admin {
        let admin = connection.patient().await?;
        let version: i32 =
            sqlx::query_scalar("SELECT current_setting('server_version_num')::integer")
                .fetch_one(&admin)
                .await?;
        if version < 150_000 {
            bail!("Aulora needs Postgres 15 or newer");
        }
        accounts.roles(&admin).await?;
        if database_exists(&admin, &name).await? {
            accounts.close(&admin, &name).await?;
        } else {
            // An empty one in its place would look like a new server.
            for kind in [BEFORE, FAILED] {
                if let Some(kept) = set_aside(&admin, &beside(&name, kind), None).await?.pop() {
                    bail!(
                        "the database {name} is gone, and {kept} is still there from before a \
                         restore. Nothing was created. Run auloractl restore --undo to go back to it"
                    );
                }
            }
            accounts.create(&admin, &name).await?;
        }
        stopping::close(&admin).await;
    } else {
        stopping::close(&accounts.owner.patient().await?).await;
    }
    accounts.prepare(&name).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_taken_apart() {
        let url = "postgres://aulora_server:p%40ss%2Fword@postgres:5432/aulora";
        let parsed = Connection::parse(url).unwrap();
        assert_eq!(parsed.user, "aulora_server");
        assert_eq!(parsed.password, "p@ss/word");
        assert_eq!(parsed.database, "aulora");
        let other = parsed.with_database("aulora_restore_x");
        assert_eq!(other.url.path(), "/aulora_restore_x");
        assert_eq!(other.password, "p@ss/word");
        for bad in [
            "postgres://postgres:5432",
            "postgres://u:p@h/",
            "https://u:p@h/db",
            "postgres://h/db",
            "postgres://u:%zz@h/db",
        ] {
            assert!(Connection::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn two_accounts_may_not_be_one() {
        let env = |server: &str| {
            Env::new([
                ("AULORA_MIGRATION_DATABASE_URL", "postgres://owner:a@h/db"),
                ("DATABASE_URL", server),
            ])
        };
        assert!(Accounts::from_env(&env("postgres://server:b@h/db")).is_ok());
        assert!(Accounts::from_env(&env("postgres://owner:a@h/db")).is_err());
        assert!(Accounts::from_env(&env("postgres://server:b@h/other")).is_err());
    }
}
