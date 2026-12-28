//! The first owner. Until someone claims the server with the setup token, and
//! until a relay has accepted a test mail, nobody else can make an account.
use super::{
    Client, accounts, digest, limited, password, secret,
    sessions::{self, Proof},
    settings,
};
use crate::{Address, Ctx, Error, Result, State, access, http::Body, mail};
use aulora_api::{
    Id,
    identity::{Claim, Setup},
};
use axum::{Json, extract::State as Shared, response::Response};
use sqlx::PgConnection;
use subtle::ConstantTimeEq;

const TOKEN_MS: i64 = 24 * 60 * 60 * 1000;
/// Shorter ones could be guessed.
const MIN_ENV_TOKEN: usize = 16;
const MAX_WORKSPACE: usize = 80;

struct Row {
    token_hash: Option<Vec<u8>>,
    token_expires_at: Option<i64>,
    claimed: bool,
}

async fn read(db: &mut PgConnection, lock: bool) -> Result<Row> {
    let sql = format!(
        "SELECT token_hash, token_expires_at, claimed_at IS NOT NULL FROM setup{}",
        if lock { " FOR UPDATE" } else { "" }
    );
    let (token_hash, token_expires_at, claimed) =
        sqlx::query_as::<_, (Option<Vec<u8>>, Option<i64>, bool)>(&sql)
            .fetch_one(db)
            .await?;
    Ok(Row {
        token_hash,
        token_expires_at,
        claimed,
    })
}

pub(super) async fn status(Shared(state): Shared<State>) -> Result<Json<Setup>> {
    let mut db = state.pool().acquire().await?;
    let (claimed, complete) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT claimed_at IS NOT NULL, claimed_at IS NOT NULL AND mail_accepted_at IS NOT NULL
         FROM setup",
    )
    .fetch_one(&mut *db)
    .await?;
    Ok(Json(Setup { claimed, complete }))
}

/// Refuses new accounts until the server has an owner and can send mail.
pub(super) async fn require_complete(db: &mut PgConnection) -> Result<()> {
    sqlx::query("SELECT 1 FROM setup WHERE claimed_at IS NOT NULL AND mail_accepted_at IS NOT NULL")
        .fetch_optional(db)
        .await?
        .map(|_| ())
        .ok_or_else(|| Error::conflict("This server isn't set up yet. Ask its operator."))
}

fn claimed() -> Error {
    Error::conflict("This server already has an owner.")
}

/// Whether the token may claim the server now.
fn check(state: &State, row: &Row, token: &str, now: i64) -> Result<()> {
    if row.claimed {
        return Err(claimed());
    }
    let given = digest(token);
    if let Some(fixed) = state.env().get("SETUP_TOKEN") {
        if fixed.len() < MIN_ENV_TOKEN {
            return Err(anyhow::anyhow!("SETUP_TOKEN needs {MIN_ENV_TOKEN} characters").into());
        }
        return if bool::from(digest(fixed).ct_eq(&given)) {
            Ok(())
        } else {
            Err(Error::invalid("That setup token is wrong."))
        };
    }
    let (Some(hash), Some(expires_at)) = (&row.token_hash, row.token_expires_at) else {
        return Err(Error::invalid(
            "No setup token is waiting. Run the setup command again to get one.",
        ));
    };
    if !bool::from(hash.ct_eq(&given)) {
        return Err(Error::invalid("That setup token is wrong."));
    }
    if expires_at <= now {
        return Err(Error::invalid(
            "The setup token has expired. Run the setup command again to get another.",
        ));
    }
    Ok(())
}

pub(super) async fn claim(
    client: Client,
    address: Address,
    Shared(state): Shared<State>,
    Body(wire): Body<Claim>,
) -> Result<Response> {
    let minimum = {
        let mut db = state.pool().acquire().await?;
        let row = read(&mut db, false).await?;
        // Only wrong tokens count, so a flood can't keep the operator out.
        if let Err(refused) = check(&state, &row, &wire.token, state.now()) {
            drop(db);
            limited(&state, &format!("claim:{}", address.as_str()), 10, 2).await?;
            limited(&state, "claim", 300, 20).await?;
            return Err(refused);
        }
        settings::load(&state, &mut db).await?.min_password()
    };
    let owner = Owner::new(&wire.workspace, &wire.email, &wire.name)?;
    password::acceptable_for_owner(&wire.password, minimum)?;
    let hash = password::hash(wire.password).await?;
    let mut ctx = Ctx::begin(&state, None).await?;
    // Two claims take turns here, and the second finds the server claimed.
    let row = read(ctx.db(), true).await?;
    check(&state, &row, &wire.token, ctx.now)?;
    let user = own(&mut ctx, &owner, &hash).await?;
    let sign_in = sessions::start(&mut ctx, &user, Proof::Password, &wire.device).await?;
    ctx.commit().await?;
    Ok(sessions::respond(client, sign_in))
}

struct Owner {
    workspace: String,
    email: String,
    name: String,
}

impl Owner {
    fn new(workspace: &str, email: &str, name: &str) -> Result<Self> {
        let workspace = workspace.split_whitespace().collect::<Vec<_>>().join(" ");
        let length = workspace.chars().count();
        if !(1..=MAX_WORKSPACE).contains(&length) || workspace.chars().any(char::is_control) {
            return Err(Error::invalid(format!(
                "Enter a workspace name of up to {MAX_WORKSPACE} characters."
            )));
        }
        Ok(Self {
            workspace,
            email: mail::address(email)?,
            name: accounts::name(name)?,
        })
    }
}

/// Creates the first owner. The caller holds the setup row and checked it.
async fn own(ctx: &mut Ctx, owner: &Owner, password_hash: &str) -> Result<Id> {
    accounts::lock_email(ctx, &owner.email).await?;
    if accounts::by_email(ctx.db(), &owner.email).await?.is_some() {
        return Err(Error::conflict("That address already has an account."));
    }
    let new = accounts::NewAccount {
        email: &owner.email,
        verified: false,
        name: &owner.name,
        password_hash: Some(password_hash),
        identity: None,
    };
    let user = accounts::create(ctx, new).await?;
    access::claim_owner(ctx, &user, &owner.workspace).await?;
    let now = ctx.now;
    sqlx::query(
        "UPDATE setup SET owner_id = $1, claimed_at = $2, workspace = $3, token_hash = NULL,
            token_expires_at = NULL",
    )
    .bind(user.as_str())
    .bind(now)
    .bind(&owner.workspace)
    .execute(ctx.db())
    .await?;
    Ok(user)
}

/// A new setup token for the installer to print once. `None` if the server has
/// an owner, if `SETUP_TOKEN` sets one, or if an earlier token still works and
/// `rotate` is off. Only a digest is stored, so a lost token can't be shown.
pub async fn issue_setup_token(state: &State, rotate: bool) -> Result<Option<String>> {
    if state.env().get("SETUP_TOKEN").is_some() {
        return Ok(None);
    }
    let mut ctx = Ctx::begin(state, None).await?;
    let row = read(ctx.db(), true).await?;
    let waiting = row.token_expires_at.is_some_and(|at| at > ctx.now);
    if row.claimed || (waiting && !rotate) {
        return Ok(None);
    }
    let (token, expires_at) = (secret(), ctx.now + TOKEN_MS);
    sqlx::query("UPDATE setup SET token_hash = $1, token_expires_at = $2")
        .bind(digest(&token))
        .bind(expires_at)
        .execute(ctx.db())
        .await?;
    ctx.commit().await?;
    Ok(Some(token))
}

/// Claims the server for `OWNER_EMAIL` and `OWNER_PASSWORD`, if both are set
/// and nobody owns it yet. Returns whether it did.
pub async fn seed_owner(state: &State) -> Result<bool> {
    let env = state.env();
    let (Some(email), Some(password)) = (env.get("OWNER_EMAIL"), env.exact("OWNER_PASSWORD"))
    else {
        return Ok(false);
    };
    let workspace = env.get("WORKSPACE_NAME").unwrap_or("Aulora");
    let owner = Owner::new(workspace, email, env.get("OWNER_NAME").unwrap_or(workspace))?;
    let minimum = {
        let mut db = state.pool().acquire().await?;
        if read(&mut db, false).await?.claimed {
            return Ok(false);
        }
        settings::load(state, &mut db).await?.min_password()
    };
    password::acceptable_for_owner(password, minimum)?;
    let hash = password::hash(password.to_owned()).await?;
    let mut ctx = Ctx::begin(state, None).await?;
    if read(ctx.db(), true).await?.claimed {
        return Ok(false);
    }
    own(&mut ctx, &owner, &hash).await?;
    ctx.commit().await?;
    Ok(true)
}
