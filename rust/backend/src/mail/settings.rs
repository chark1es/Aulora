//! Which relay to use: what an owner saved, or else the environment.
use super::{letter::line, mime::Sender};
use crate::{Answer, Ctx, Error, Result, State, View, access};
use aulora_api::{
    Id,
    identity::{ChangeMail, GetMailSettings, MailProvider, MailSettings, Source, Tls},
};
use aulora_crypto::{Context, scope};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection};

/// Never printed: it holds the relay's password.
pub(crate) struct Config {
    pub(super) sender: Sender,
    pub(super) relay: Relay,
    /// Of the saved settings. The environment has none.
    pub(super) revision: Option<String>,
}

pub(super) enum Relay {
    Smtp {
        host: String,
        port: u16,
        tls: Tls,
        credentials: Option<(String, String)>,
    },
    Resend {
        key: String,
    },
}

struct Row {
    provider: String,
    sender: String,
    host: String,
    port: i32,
    tls: String,
    username: String,
    password_sealed: Option<String>,
    resend_key_sealed: Option<String>,
    revision: String,
    tested_at: Option<i64>,
}

const PASSWORD: &str = "smtp-password";
const RESEND: &str = "resend-api-key";

fn context(record: &str) -> Context {
    Context::new(scope::EMAIL_SETTING).record(record)
}

fn tls(name: &str) -> Option<Tls> {
    match name {
        "implicit" => Some(Tls::Implicit),
        "starttls" => Some(Tls::Starttls),
        "none" => Some(Tls::None),
        _ => None,
    }
}

type Columns = (
    String,
    String,
    String,
    i32,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    Option<i64>,
);

async fn saved(db: &mut PgConnection, lock: bool) -> Result<Option<Row>> {
    let sql = format!(
        "SELECT provider, sender, host, port, tls, username, password_sealed,
            resend_key_sealed, revision, tested_at FROM mail_settings{}",
        if lock { " FOR UPDATE" } else { "" }
    );
    let row = sqlx::query_as::<_, Columns>(AssertSqlSafe(sql))
        .fetch_optional(db)
        .await?;
    Ok(row.map(|row| Row {
        provider: row.0,
        sender: row.1,
        host: row.2,
        port: row.3,
        tls: row.4,
        username: row.5,
        password_sealed: row.6,
        resend_key_sealed: row.7,
        revision: row.8,
        tested_at: row.9,
    }))
}

fn open(state: &State, record: &str, sealed: Option<&str>) -> Result<Option<String>> {
    sealed
        .map(|sealed| state.keys().open_string(&context(record), sealed))
        .transpose()
        .map_err(|e| anyhow::Error::from(e).into())
}

fn missing() -> Error {
    Error::conflict("This server can't send mail yet. Ask an owner to set it up.")
}

fn wrong(what: &'static str) -> Error {
    Error::Internal(anyhow::anyhow!("{what} is invalid"))
}

/// The relay in use. Fails with a message for people if there is none.
pub(crate) async fn configured(state: &State, db: &mut PgConnection) -> Result<Config> {
    match saved(db, false).await? {
        Some(row) => from_row(state, &row),
        None => from_env(state)?.ok_or_else(missing),
    }
}

/// Tells whether the way to the relay is still the same. It is a digest with
/// the password in it, so seal it before you store it. `None` without a relay
/// or with settings that can't be used, which [`super::reach`] explains.
pub(crate) async fn fingerprint(state: &State, db: &mut PgConnection) -> Result<Option<String>> {
    let config = match configured(state, db).await {
        Ok(config) => config,
        Err(Error::Database(e)) => return Err(e.into()),
        Err(_) => return Ok(None),
    };
    let way = match &config.relay {
        Relay::Smtp {
            host,
            port,
            tls,
            credentials,
        } => serde_json::to_string(&(host, port, tls, credentials))?,
        Relay::Resend { key } => serde_json::to_string(key)?,
    };
    let digest = Sha256::digest(way.as_bytes());
    Ok(Some(digest.iter().map(|b| format!("{b:02x}")).collect()))
}

fn from_row(state: &State, row: &Row) -> Result<Config> {
    let relay = if row.provider == "resend" {
        let key = open(state, RESEND, row.resend_key_sealed.as_deref())?;
        Relay::Resend {
            key: key.ok_or_else(missing)?,
        }
    } else {
        let password = open(state, PASSWORD, row.password_sealed.as_deref())?;
        Relay::Smtp {
            host: row.host.clone(),
            port: u16::try_from(row.port).map_err(|_| wrong("the saved mail port"))?,
            tls: tls(&row.tls).ok_or_else(|| wrong("the saved mail encryption"))?,
            credentials: (!row.username.is_empty())
                .then(|| (row.username.clone(), password.unwrap_or_default())),
        }
    };
    Ok(Config {
        sender: Sender::parse(&row.sender).ok_or_else(|| wrong("the saved sender"))?,
        relay,
        revision: Some(row.revision.clone()),
    })
}

fn from_env(state: &State) -> Result<Option<Config>> {
    let env = state.env();
    let provider = env.get("AULORA_EMAIL_PROVIDER").map(str::to_lowercase);
    let key = env.get("RESEND_API_KEY");
    let host = env.get("SMTP_HOST");
    let relay = match (provider.as_deref(), key, host) {
        (Some("resend") | None, Some(key), _) => Relay::Resend { key: key.into() },
        (Some("smtp") | None, _, Some(host)) => {
            let tls = match env.get("SMTP_TLS") {
                None => Tls::Starttls,
                Some(name) => tls(name).ok_or_else(|| wrong("SMTP_TLS"))?,
            };
            let port = match env.get("SMTP_PORT") {
                None if tls == Tls::Implicit => 465,
                None => 587,
                Some(port) => port.parse().map_err(|_| wrong("SMTP_PORT"))?,
            };
            let password = env.exact("SMTP_PASSWORD").unwrap_or_default();
            let credentials = env
                .get("SMTP_USER")
                .map(|user| (user.to_owned(), password.to_owned()));
            if tls == Tls::None && credentials.is_some() {
                return Err(wrong("SMTP_TLS=none together with SMTP_USER"));
            }
            Relay::Smtp {
                host: host.into(),
                port,
                tls,
                credentials,
            }
        }
        _ => return Ok(None),
    };
    let sender = env.get("AULORA_EMAIL_FROM").ok_or_else(missing)?;
    let sender = Sender::parse(sender).ok_or_else(|| wrong("AULORA_EMAIL_FROM"))?;
    Ok(Some(Config {
        sender,
        relay,
        revision: None,
    }))
}

/// Notes that a relay accepted a test. `false` if the settings that were
/// tested aren't the ones in use any more.
pub(super) async fn tested(db: &mut PgConnection, config: &Config, now: i64) -> Result<bool> {
    let current = saved(db, true).await?.map(|row| row.revision);
    if current != config.revision {
        return Ok(false);
    }
    sqlx::query("UPDATE mail_settings SET tested_at = $1")
        .bind(now)
        .execute(db)
        .await?;
    Ok(true)
}

/// Checks and stores an owner's choice. A new host or username needs the
/// password again, so that a saved password can't be sent somewhere else.
pub(super) async fn save(ctx: &mut Ctx, owner: &Id, wire: ChangeMail) -> Result<()> {
    let state = ctx.state.clone();
    let now = ctx.now;
    let old = saved(ctx.db(), true).await?;
    let sender = line(&wire.sender);
    if Sender::parse(&sender).is_none() {
        return Err(Error::invalid(
            "Enter a sender such as Aulora <aulora@example.com>.",
        ));
    }
    let host = wire.host.trim().to_lowercase();
    let username = wire.username.trim().to_owned();
    let smtp = wire.provider == MailProvider::Smtp;
    if smtp && !valid_host(&host) {
        return Err(Error::invalid("Enter the relay's host name."));
    }
    if smtp && wire.port == 0 {
        return Err(Error::invalid("Enter the relay's port."));
    }
    if smtp && wire.tls == Tls::None && !username.is_empty() {
        return Err(Error::invalid(
            "A password must not be sent without encryption. Choose STARTTLS or TLS.",
        ));
    }
    let given = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
    let seal = |record: &str, value: &str| {
        state
            .keys()
            .seal_string(&context(record), value)
            .map_err(anyhow::Error::from)
    };
    let same_relay = old
        .as_ref()
        .is_some_and(|row| row.host == host && row.username == username);
    let password_sealed = match given(wire.password) {
        Some(password) => Some(seal(PASSWORD, &password)?),
        None if same_relay => old.as_ref().and_then(|row| row.password_sealed.clone()),
        None => None,
    };
    if smtp && !username.is_empty() && password_sealed.is_none() {
        return Err(Error::invalid("Enter the relay's password."));
    }
    let resend_key_sealed = match given(wire.resend_key) {
        Some(key) => Some(seal(RESEND, key.trim())?),
        None => old.as_ref().and_then(|row| row.resend_key_sealed.clone()),
    };
    if !smtp && resend_key_sealed.is_none() {
        return Err(Error::invalid("Enter a Resend API key."));
    }
    let revision = ctx.new_id();
    sqlx::query(
        "INSERT INTO mail_settings (provider, sender, host, port, tls, username,
            password_sealed, resend_key_sealed, revision, updated_at, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (singleton) DO UPDATE SET provider = excluded.provider,
            sender = excluded.sender, host = excluded.host, port = excluded.port,
            tls = excluded.tls, username = excluded.username,
            password_sealed = excluded.password_sealed,
            resend_key_sealed = excluded.resend_key_sealed, revision = excluded.revision,
            tested_at = NULL, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
    )
    .bind(if smtp { "smtp" } else { "resend" })
    .bind(sender)
    .bind(host)
    .bind(i32::from(if smtp { wire.port } else { 443 }))
    .bind(match wire.tls {
        Tls::Implicit => "implicit",
        Tls::Starttls => "starttls",
        Tls::None => "none",
    })
    .bind(username)
    .bind(password_sealed)
    .bind(resend_key_sealed)
    .bind(revision.as_str())
    .bind(now)
    .bind(owner.as_str())
    .execute(ctx.db())
    .await?;
    Ok(())
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
}

impl Answer for GetMailSettings {
    async fn run(self, view: &mut View) -> Result<MailSettings> {
        let (user, now) = (view.caller.user.clone(), view.now);
        access::require_owner(view.db(), &user, now).await?;
        if let Some(row) = saved(view.db(), false).await? {
            return Ok(MailSettings {
                source: Source::Owner,
                provider: Some(if row.provider == "resend" {
                    MailProvider::Resend
                } else {
                    MailProvider::Smtp
                }),
                sender: row.sender,
                host: row.host,
                port: u16::try_from(row.port).unwrap_or_default(),
                tls: tls(&row.tls).unwrap_or(Tls::Starttls),
                username: row.username,
                has_password: row.password_sealed.is_some(),
                has_resend_key: row.resend_key_sealed.is_some(),
                tested_at: row.tested_at,
            });
        }
        // What the deployment set is never shown, only that it did.
        let config = from_env(&view.state).ok().flatten();
        Ok(MailSettings {
            source: if config.is_some() {
                Source::Environment
            } else {
                Source::Unset
            },
            provider: config.as_ref().map(|config| match config.relay {
                Relay::Smtp { .. } => MailProvider::Smtp,
                Relay::Resend { .. } => MailProvider::Resend,
            }),
            sender: String::new(),
            host: String::new(),
            port: 587,
            tls: Tls::Starttls,
            username: String::new(),
            has_password: false,
            has_resend_key: false,
            tested_at: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::send::{self, Seen};
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    /// What a relay hears when it is only looked at.
    async fn heard(sign_in: bool) -> Vec<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = Config {
            sender: Sender::parse("Aulora <aulora@team.example>").unwrap(),
            relay: Relay::Smtp {
                host: "127.0.0.1".into(),
                port: listener.local_addr().unwrap().port(),
                tls: Tls::None,
                credentials: Some(("aulora".into(), "synthetic".into())),
            },
            revision: None,
        };
        let relay = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read).lines();
            write.write_all(b"220 relay.example\r\n").await.unwrap();
            let mut words = Vec::new();
            while let Ok(Some(line)) = read.next_line().await {
                let word = line.split(' ').next().unwrap_or_default();
                let reply: &[u8] = match word {
                    "EHLO" => b"250-relay.example\r\n250 AUTH PLAIN\r\n",
                    "AUTH" => b"235 welcome\r\n",
                    // Some hang up without a goodbye.
                    "QUIT" => b"",
                    _ => b"250 ok\r\n",
                };
                // Never the password.
                words.push(if word == "AUTH" {
                    word.into()
                } else {
                    line.clone()
                });
                if reply.is_empty() {
                    break;
                }
                write.write_all(reply).await.unwrap();
            }
            words
        });
        let seen = if sign_in {
            Seen::SignedIn
        } else {
            Seen::Greets
        };
        let looked = send::reach(&config, "team.example", sign_in).await;
        assert_eq!(looked, Ok(seen));
        relay.await.unwrap()
    }

    #[tokio::test]
    async fn a_look_at_the_relay_signs_in_only_if_asked() {
        assert_eq!(heard(false).await, ["EHLO team.example", "NOOP", "QUIT"]);
        // Then it also names the sender, whom a relay can refuse, and sends nothing.
        assert_eq!(
            heard(true).await,
            [
                "EHLO team.example",
                "AUTH",
                "MAIL FROM:<aulora@team.example>",
                "NOOP",
                "QUIT"
            ]
        );
    }
}
