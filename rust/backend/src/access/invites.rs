//! Invitations, the allowlist and joining.
use super::{
    Permission, Scope, WORKSPACE,
    account::{admit, normal_email},
    audit, change,
    codes::{CodeKey, digest},
    manage, maybe, settings,
    store::{self, look},
    views,
};
use crate::{
    Answer, Ctx, Error, Guesses, Handle, Result, State, View, limit,
    mail::{self, About, Letter},
    stored_id,
};
use aulora_api::{
    Code, Id,
    access::{
        AllowAddress, AllowedAddress, Allowlist, CreateInvite, DeleteInvite, DisallowAddress,
        Expiry, GetJoining, InspectInvite, Invite, InviteKind, InviteMail, InvitePreview,
        InviteStatus, Invites, Join, Joining, Page, RedeemInvite, Redemption, RevokeInvite,
        normalize_code,
    },
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashMap;

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MAX_USES: i32 = 100_000;
const MAX_NOTE: usize = 80;
/// Invites of one person that still work.
const MAX_PENDING: i64 = 50;
const MAX_ALLOWLIST: i64 = 1000;

fn is_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    let clean =
        |part: &str| !part.contains(|c: char| c.is_whitespace() || c.is_control() || c == '@');
    let dotted = domain
        .split_once('.')
        .is_some_and(|(name, rest)| !name.is_empty() && !rest.is_empty());
    value.len() <= 254 && !local.is_empty() && dotted && clean(local) && clean(domain)
}

/// `j***@example.com`: enough to recognize one's own address.
fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}***@{domain}")
        }
        None => "***".into(),
    }
}

/// Checks a code that the client made. A link has to be as long as a random
/// one, so that nobody makes one that can be guessed.
fn check_code(kind: InviteKind, code: &str) -> Result<()> {
    let normal = normalize_code(code);
    if kind != InviteKind::Code {
        let random = normal.len() == 48 && normal.bytes().all(|b| b.is_ascii_hexdigit());
        return if random {
            Ok(())
        } else {
            Err(Error::invalid("A link needs 48 random hexadecimal digits."))
        };
    }
    let allowed = code
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !allowed || !normal.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::invalid(
            "Use only letters, digits, dashes and underscores in a code.",
        ));
    }
    if !(6..=32).contains(&normal.len()) {
        return Err(Error::invalid(
            "A code has 6 to 32 characters, not counting dashes.",
        ));
    }
    Ok(())
}

#[derive(Clone)]
struct Stored {
    id: String,
    max_uses: i32,
    uses: i32,
    expires_at: Option<i64>,
    revoked_at: Option<i64>,
    email: Option<String>,
}

type StoredRow = (String, i32, i32, Option<i64>, Option<i64>, Option<String>);

/// Revoked comes before expired, and expired before used up, so that people
/// are told the most deliberate reason.
fn status(
    revoked_at: Option<i64>,
    expires_at: Option<i64>,
    max_uses: i32,
    uses: i32,
    now: i64,
) -> InviteStatus {
    if revoked_at.is_some() {
        InviteStatus::Revoked
    } else if expires_at.is_some_and(|at| at <= now) {
        InviteStatus::Expired
    } else if max_uses > 0 && uses >= max_uses {
        InviteStatus::Exhausted
    } else {
        InviteStatus::Active
    }
}

impl Stored {
    fn status(&self, now: i64) -> InviteStatus {
        status(
            self.revoked_at,
            self.expires_at,
            self.max_uses,
            self.uses,
            now,
        )
    }
}

/// The invite that a typed code stands for. A code may have had older invites,
/// so one that works wins, and otherwise the newest gives the reason.
async fn find(
    key: &CodeKey,
    db: &mut PgConnection,
    code: &str,
    now: i64,
) -> Result<Option<Stored>> {
    let rows: Vec<Stored> = sqlx::query_as::<_, StoredRow>(
        "SELECT id, max_uses, uses, expires_at, revoked_at, email FROM invites
         WHERE code_mac = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(key.mac(&digest(code)))
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(id, max_uses, uses, expires_at, revoked_at, email)| Stored {
            id,
            max_uses,
            uses,
            expires_at,
            revoked_at,
            email,
        },
    )
    .collect();
    let active = rows
        .iter()
        .find(|row| row.status(now) == InviteStatus::Active);
    Ok(active.or(rows.first()).cloned())
}

/// [`find`] for someone who isn't making an invite. Without a secret there has
/// never been one.
async fn look_up(
    state: &State,
    db: &mut PgConnection,
    code: &str,
    now: i64,
) -> Result<Option<Stored>> {
    match CodeKey::load(state.keys(), &mut *db).await? {
        Some(key) => find(&key, db, code, now).await,
        None => Ok(None),
    }
}

/// Mails the invite. Refuses if the server can't send mail. The queued copy is
/// sealed, because it holds the code.
async fn send(
    ctx: &mut Ctx,
    invite: &Id,
    to: &str,
    code: &str,
    expires_at: Option<i64>,
) -> Result<()> {
    let workspace = workspace_name(ctx.db()).await?;
    let origin = ctx.state.settings().origin.clone();
    let letter = Letter::new(
        to,
        &format!("You're invited to {workspace}"),
        &format!(
            "You're invited to join {workspace} on Aulora.\n\n{origin}/invite/{code}\n\n\
             The invite works once, for an account with this address."
        ),
    )
    .until(expires_at)
    .about(About::Invite(invite.clone()));
    mail::enqueue(ctx, &letter).await?;
    mailed(ctx, invite, Some(&InviteMail::Waiting { reason: None })).await
}

/// Whether somebody could still join with it, as far as nobody ended it or used it up. When it
/// ends by itself is in the letter.
pub(crate) async fn counts(db: &mut PgConnection, invite: &Id, now: i64) -> Result<bool> {
    let row = sqlx::query_as::<_, (Option<i64>, Option<i64>, i32, i32)>(
        "SELECT revoked_at, expires_at, max_uses, uses FROM invites WHERE id = $1",
    )
    .bind(invite.as_str())
    .fetch_optional(db)
    .await?;
    Ok(row.is_some_and(|(revoked_at, expires_at, max_uses, uses)| {
        let status = status(revoked_at, expires_at, max_uses, uses, now);
        matches!(status, InviteStatus::Active | InviteStatus::Expired)
    }))
}

/// Notes what became of the mail, and tells everyone who has the list open. `None` if it wasn't
/// sent because the invite was over first.
pub(crate) async fn mailed(ctx: &mut Ctx, invite: &Id, mail: Option<&InviteMail>) -> Result<()> {
    let (state, reason) = match mail {
        None => (None, None),
        Some(InviteMail::Waiting { reason }) => (Some("waiting"), reason.as_deref()),
        Some(InviteMail::Sent) => (Some("sent"), None),
        Some(InviteMail::Failed { reason }) => (Some("failed"), Some(reason.as_str())),
    };
    let changed = sqlx::query(
        "UPDATE invites SET mail_state = $2, mail_error = $3
         WHERE id = $1 AND (mail_state, mail_error) IS DISTINCT FROM ($2, $3)",
    )
    .bind(invite.as_str())
    .bind(state)
    .bind(reason)
    .execute(ctx.db())
    .await?;
    if changed.rows_affected() > 0 {
        told(ctx, invite);
    }
    Ok(())
}

/// Whoever isn't a member any more knows the links and codes that they made, and would let
/// themselves in again. One for the address of somebody else lets in nobody but them, so it stays.
pub(super) async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
    let now = ctx.now;
    let ended: Vec<String> = sqlx::query_scalar(
        "UPDATE invites SET revoked_at = $2 WHERE created_by = $1
            AND (email IS NULL OR email = (SELECT email FROM addresses WHERE user_id = $1))
         AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > $2)
         AND (max_uses = 0 OR uses < max_uses) RETURNING id",
    )
    .bind(user.as_str())
    .bind(now)
    .fetch_all(ctx.db())
    .await?;
    for invite in ended {
        let invite = stored_id(invite)?;
        told(ctx, &invite);
        audit(ctx, "invite.revoke", Some(&invite), json!({"user": user})).await?;
    }
    Ok(())
}

/// Whoever may see invites gets this one again.
fn told(ctx: &mut Ctx, invite: &Id) {
    ctx.emit(WORKSPACE, "invite", json!({"id": invite}));
}

impl Handle for CreateInvite {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let actor = manage(ctx, Permission::CreateInvites, &Scope::Workspace).await?;
        let (user, now) = (actor.user().clone(), ctx.now);
        limit::take(ctx.db(), now, &format!("access.invite:{user}"), 20, 20).await?;
        let code = self.code.trim();
        check_code(self.kind, code)?;
        let note = maybe(self.note.as_deref(), "The note", MAX_NOTE, false)?;
        let email = match self.email.as_deref().map(normal_email) {
            Some(email) if email.is_empty() => None,
            Some(email) if !is_email(&email) => {
                return Err(Error::invalid("Enter an address like sam@example.com."));
            }
            other => other,
        };
        let (kind, uses) = match self.kind {
            InviteKind::Link => ("link", 0),
            InviteKind::Code => ("code", 1),
            InviteKind::Email => ("email", 1),
        };
        if self.kind == InviteKind::Email && email.is_none() {
            return Err(Error::invalid("Enter the address that the invite is for."));
        }
        let max_uses = match self.max_uses {
            Some(count) if self.kind != InviteKind::Email => count,
            _ => uses,
        };
        if !(0..=MAX_USES).contains(&max_uses) {
            return Err(Error::invalid(format!(
                "Choose up to {MAX_USES} uses, or 0 for no limit."
            )));
        }
        let expires_at = match self.expires {
            Expiry::Week => Some(now + WEEK_MS),
            Expiry::Never => None,
            Expiry::At(at) if at > now => Some(at),
            Expiry::At(_) => return Err(Error::invalid("Choose a time in the future.")),
        };
        let pending: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM invites WHERE created_by = $1 AND revoked_at IS NULL
             AND (expires_at IS NULL OR expires_at > $2) AND (max_uses = 0 OR uses < max_uses)",
        )
        .bind(user.as_str())
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        if pending >= MAX_PENDING {
            return Err(Error::conflict(
                "You have too many open invites. Revoke some first.",
            ));
        }
        let state = ctx.state.clone();
        let key = CodeKey::load_or_make(state.keys(), ctx.db()).await?;
        let same = find(&key, ctx.db(), code, now).await?;
        if same.is_some_and(|invite| invite.status(now) == InviteStatus::Active) {
            return Err(Error::conflict("That code is already in use."));
        }
        // Four characters of a short code would give too much of it away. A
        // link may have come as a whole address.
        let shown = match self.kind {
            InviteKind::Code => code.to_owned(),
            _ => normalize_code(code),
        };
        let hint = &shown[shown.len() - if shown.len() < 12 { 2 } else { 4 }..];
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO invites (id, kind, code_mac, hint, created_by, created_at, max_uses,
                expires_at, email, note) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(id.as_str())
        .bind(kind)
        .bind(key.mac(&digest(code)))
        .bind(hint)
        .bind(user.as_str())
        .bind(now)
        .bind(max_uses)
        .bind(expires_at)
        .bind(&email)
        .bind(&note)
        .execute(ctx.db())
        .await?;
        if let (InviteKind::Email, Some(to)) = (self.kind, &email) {
            send(ctx, &id, to, &shown, expires_at).await?;
        } else {
            told(ctx, &id);
        }
        let metadata = json!({
            "kind": kind, "maxUses": max_uses, "expiresAt": expires_at,
            "email": email, "note": note,
        });
        audit(ctx, "invite.create", Some(&id), metadata).await?;
        Ok(id)
    }
}

impl Handle for RevokeInvite {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::DeleteInvites, &Scope::Workspace).await?;
        let now = ctx.now;
        let revoked =
            sqlx::query_scalar::<_, Option<i64>>("SELECT revoked_at FROM invites WHERE id = $1")
                .bind(self.invite.as_str())
                .fetch_optional(ctx.db())
                .await?
                .ok_or_else(Error::not_found)?;
        if revoked.is_some() {
            return Ok(());
        }
        // A letter that still waits won't go out.
        sqlx::query(
            "UPDATE invites SET revoked_at = $2, mail_state = nullif(mail_state, 'waiting'),
                mail_error = CASE WHEN mail_state = 'waiting' THEN NULL ELSE mail_error END
             WHERE id = $1",
        )
        .bind(self.invite.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        told(ctx, &self.invite);
        audit(ctx, "invite.revoke", Some(&self.invite), json!({})).await
    }
}

impl Handle for DeleteInvite {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::DeleteInvites, &Scope::Workspace).await?;
        let (kind, created_by) = sqlx::query_as::<_, (String, String)>(
            "DELETE FROM invites WHERE id = $1 RETURNING kind, created_by",
        )
        .bind(self.invite.as_str())
        .fetch_optional(ctx.db())
        .await?
        .ok_or_else(Error::not_found)?;
        told(ctx, &self.invite);
        let metadata = json!({"kind": kind, "createdBy": created_by});
        audit(ctx, "invite.delete", Some(&self.invite), metadata).await
    }
}

async fn address(db: &mut PgConnection, user: &Id) -> Result<Option<(String, bool)>> {
    Ok(
        sqlx::query_as("SELECT email, verified FROM addresses WHERE user_id = $1")
            .bind(user.as_str())
            .fetch_optional(db)
            .await?,
    )
}

fn verify_first() -> Error {
    Error::new(Code::Denied, "Verify your email address first.")
}

impl Handle for RedeemInvite {
    const GUESSES: Guesses = Some("access.redeem");

    async fn run(self, ctx: &mut Ctx) -> Result<bool> {
        let (user, now) = (ctx.user()?, ctx.now);
        // Alone from here on, so the last use can't be taken twice and a ban
        // can't slip in between.
        change(ctx.db()).await?;
        let state = ctx.state.clone();
        let invite = look_up(&state, ctx.db(), &self.code, now)
            .await?
            .ok_or_else(|| Error::new(Code::NotFound, "There's no invite with that code."))?;
        let status = invite.status(now);
        match status {
            InviteStatus::Revoked => return Err(Error::conflict("This invite was revoked.")),
            InviteStatus::Expired => return Err(Error::conflict("This invite has expired.")),
            InviteStatus::Active | InviteStatus::Exhausted => {}
        }
        // A member uses nothing up, also with an invite that is used up.
        if store::person(ctx.db(), &user, now).await?.active() {
            return Ok(false);
        }
        if status == InviteStatus::Exhausted {
            return Err(Error::conflict("This invite has been used up."));
        }
        if let Some(email) = &invite.email {
            match address(ctx.db(), &user).await? {
                Some((own, true)) if own == *email => {}
                Some((own, false)) if own == *email => return Err(verify_first()),
                _ => {
                    return Err(Error::new(
                        Code::Denied,
                        "This invite is for a different email address.",
                    ));
                }
            }
        }
        if !admit(ctx, &user).await? {
            return Ok(false);
        }
        sqlx::query("UPDATE invites SET uses = uses + 1 WHERE id = $1")
            .bind(&invite.id)
            .execute(ctx.db())
            .await?;
        sqlx::query("INSERT INTO invite_redemptions VALUES ($1, $2, $3)")
            .bind(&invite.id)
            .bind(user.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        let id = stored_id(invite.id)?;
        told(ctx, &id);
        audit(ctx, "invite.redeem", Some(&id), json!({})).await?;
        Ok(true)
    }
}

/// Whether the allowlist has this address or its domain.
async fn allowlisted(db: &mut PgConnection, email: &str) -> Result<bool> {
    let domain = email.rfind('@').map_or("", |at| &email[at..]);
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM allowlist WHERE pattern IN ($1, $2))")
            .bind(email)
            .bind(domain)
            .fetch_one(db)
            .await?,
    )
}

impl Handle for Join {
    async fn run(self, ctx: &mut Ctx) -> Result<bool> {
        let (user, now) = (ctx.user()?, ctx.now);
        change(ctx.db()).await?;
        if store::person(ctx.db(), &user, now).await?.active() {
            return Ok(false);
        }
        if !settings::claimed(ctx.db()).await? {
            return Err(Error::not_found());
        }
        let open = !settings::load(ctx.db()).await?.invite_only;
        if !open {
            let (email, verified) = address(ctx.db(), &user).await?.unwrap_or_default();
            if !allowlisted(ctx.db(), &email).await? {
                return Err(Error::new(
                    Code::Denied,
                    "You need an invite to join this workspace.",
                ));
            }
            if !verified {
                return Err(verify_first());
            }
        }
        if !admit(ctx, &user).await? {
            return Ok(false);
        }
        let (action, via) = if open {
            ("member.join", "open")
        } else {
            ("allowlist.join", "verified-email")
        };
        audit(ctx, action, Some(&user), json!({"via": via})).await?;
        Ok(true)
    }
}

impl Handle for AllowAddress {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let actor = manage(ctx, Permission::CreateInvites, &Scope::Workspace).await?;
        let pattern = normal_email(&self.pattern);
        // A domain is an address without a name in front.
        let valid = match pattern.strip_prefix('@') {
            Some(domain) => is_email(&format!("x@{domain}")),
            None => is_email(&pattern),
        };
        if !valid {
            return Err(Error::invalid(
                "Enter an address like sam@example.com, or a domain like @example.com.",
            ));
        }
        let note = maybe(self.note.as_deref(), "The note", MAX_NOTE, false)?;
        let known = sqlx::query_scalar("SELECT id FROM allowlist WHERE pattern = $1")
            .bind(&pattern)
            .fetch_optional(ctx.db())
            .await?;
        if let Some(id) = known {
            return stored_id(id);
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM allowlist")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_ALLOWLIST {
            return Err(Error::conflict("The allowlist is full."));
        }
        let (id, now) = (ctx.new_id(), ctx.now);
        sqlx::query("INSERT INTO allowlist VALUES ($1, $2, $3, $4, $5)")
            .bind(id.as_str())
            .bind(&pattern)
            .bind(note)
            .bind(actor.user().as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        audit(ctx, "allowlist.add", Some(&id), json!({"pattern": pattern})).await?;
        Ok(id)
    }
}

impl Handle for DisallowAddress {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage(ctx, Permission::DeleteInvites, &Scope::Workspace).await?;
        let pattern: String =
            sqlx::query_scalar("DELETE FROM allowlist WHERE id = $1 RETURNING pattern")
                .bind(self.entry.as_str())
                .fetch_optional(ctx.db())
                .await?
                .ok_or_else(Error::not_found)?;
        let metadata = json!({"pattern": pattern});
        audit(ctx, "allowlist.remove", Some(&self.entry), metadata).await
    }
}

/// Whoever makes invites or removes them may see them.
pub(super) async fn sees(db: &mut PgConnection, user: &Id, now: i64) -> Result<bool> {
    let member = look(db, user, &Scope::Workspace, now).await?;
    Ok(member.has(Permission::CreateInvites) || member.has(Permission::DeleteInvites))
}

async fn see_invites(view: &mut View) -> Result<()> {
    let (user, now) = (view.caller.user.clone(), view.now);
    if sees(view.db(), &user, now).await? {
        Ok(())
    } else {
        Err(Error::denied())
    }
}

type InviteRow = (
    String,
    String,
    String,
    String,
    i64,
    i32,
    i32,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// These invites, for a list that is open. A deleted one is missing.
pub(super) async fn some(db: &mut PgConnection, ids: &[Id], now: i64) -> Result<Vec<Invite>> {
    let rows = sqlx::query_as::<_, InviteRow>(
        "SELECT id, kind, hint, created_by, created_at, max_uses, uses, expires_at, revoked_at,
            email, note, mail_state, mail_error FROM invites WHERE id = ANY($1)",
    )
    .bind(views::ids(ids))
    .fetch_all(&mut *db)
    .await?;
    shown(db, rows, now).await
}

async fn shown(db: &mut PgConnection, rows: Vec<InviteRow>, now: i64) -> Result<Vec<Invite>> {
    let ids: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
    let mut joined: HashMap<String, Vec<Redemption>> = HashMap::new();
    for (invite, user, at) in sqlx::query_as::<_, (String, String, i64)>(
        "SELECT i.id, r.user_id, r.at FROM unnest($1::text[]) AS i(id)
         CROSS JOIN LATERAL (SELECT user_id, at FROM invite_redemptions
            WHERE invite_id = i.id ORDER BY at DESC, user_id LIMIT 10) r",
    )
    .bind(ids)
    .fetch_all(db)
    .await?
    {
        let user = stored_id(user)?;
        joined
            .entry(invite)
            .or_default()
            .push(Redemption { user, at });
    }
    rows.into_iter()
        .map(|row| {
            let (id, kind, hint, created_by, created_at) = (row.0, row.1, row.2, row.3, row.4);
            let (max_uses, uses, expires_at, revoked_at) = (row.5, row.6, row.7, row.8);
            Ok(Invite {
                kind: match kind.as_str() {
                    "email" => InviteKind::Email,
                    "code" => InviteKind::Code,
                    _ => InviteKind::Link,
                },
                status: status(revoked_at, expires_at, max_uses, uses, now),
                created_by: stored_id(created_by)?,
                created_at,
                note: row.10,
                hint,
                email: row.9,
                mail: row.11.map(|state| match state.as_str() {
                    "sent" => InviteMail::Sent,
                    "failed" => InviteMail::Failed {
                        reason: row.12.unwrap_or_default(),
                    },
                    _ => InviteMail::Waiting { reason: row.12 },
                }),
                max_uses,
                uses,
                expires_at,
                redemptions: joined.remove(&id).unwrap_or_default(),
                id: stored_id(id)?,
            })
        })
        .collect()
}

impl Answer for Invites {
    async fn run(self, view: &mut View) -> Result<Page<Invite>> {
        see_invites(view).await?;
        let now = view.now;
        let (at, id) = views::position(self.before);
        let rows = sqlx::query_as::<_, InviteRow>(
            "SELECT id, kind, hint, created_by, created_at, max_uses, uses, expires_at,
                revoked_at, email, note, mail_state, mail_error FROM invites
             WHERE $1::bigint IS NULL OR (created_at, id) < ($1, $2)
             ORDER BY created_at DESC, id DESC LIMIT $3",
        )
        .bind(at)
        .bind(id)
        .bind(views::PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let invites = shown(view.db(), rows, now).await?;
        Ok(views::page(invites, |invite| {
            (invite.created_at, invite.id.to_string())
        }))
    }
}

impl Answer for Allowlist {
    async fn run(self, view: &mut View) -> Result<Vec<AllowedAddress>> {
        see_invites(view).await?;
        sqlx::query_as::<_, (String, String, Option<String>, String, i64)>(
            "SELECT id, pattern, note, added_by, added_at FROM allowlist
             ORDER BY added_at DESC, id DESC LIMIT $1",
        )
        .bind(MAX_ALLOWLIST)
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(|(id, pattern, note, added_by, added_at)| {
            Ok(AllowedAddress {
                id: stored_id(id)?,
                pattern,
                note,
                added_by: stored_id(added_by)?,
                added_at,
            })
        })
        .collect()
    }
}

async fn workspace_name(db: &mut PgConnection) -> Result<String> {
    Ok(sqlx::query_scalar("SELECT name FROM workspace")
        .fetch_one(db)
        .await?)
}

impl Answer for InspectInvite {
    const GUESSES: Guesses = Some("access.inspect");

    async fn run(self, view: &mut View) -> Result<InvitePreview> {
        let now = view.now;
        let state = view.state.clone();
        let invite = look_up(&state, view.db(), &self.code, now).await?;
        Ok(InvitePreview {
            workspace: workspace_name(view.db()).await?,
            status: invite.as_ref().map(|invite| invite.status(now)),
            expires_at: invite.as_ref().and_then(|invite| invite.expires_at),
            restricted_to: invite
                .and_then(|invite| invite.email)
                .map(|email| mask_email(&email)),
        })
    }
}

impl Answer for GetJoining {
    async fn run(self, view: &mut View) -> Result<Joining> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let person = store::person(view.db(), &user, now).await?;
        let own = address(view.db(), &user).await?;
        let allowlisted = match &own {
            Some((email, _)) => allowlisted(view.db(), email).await?,
            None => false,
        };
        Ok(Joining {
            workspace: workspace_name(view.db()).await?,
            member: person.active(),
            invite_only: settings::load(view.db()).await?.invite_only,
            banned: person.banned,
            allowlisted,
            email_verified: own.as_ref().is_some_and(|(_, verified)| *verified),
            email_hint: own.map(|(email, _)| mask_email(&email)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_deliberate_reason_is_told() {
        use InviteStatus::{Active, Exhausted, Expired, Revoked};
        for (revoked, expires, max, uses, expected) in [
            (None, None, 0, 9, Active),
            (None, Some(11), 1, 0, Active),
            (None, Some(10), 1, 0, Expired),
            (None, Some(10), 1, 1, Expired),
            (None, None, 1, 1, Exhausted),
            (Some(1), Some(1), 1, 1, Revoked),
        ] {
            assert_eq!(status(revoked, expires, max, uses, 10), expected);
        }
    }

    #[test]
    fn a_link_must_be_long_and_a_code_readable() {
        let link = "0123456789abcdef".repeat(3);
        assert!(check_code(InviteKind::Link, &link).is_ok());
        assert!(check_code(InviteKind::Email, &link).is_ok());
        for bad in ["", "welcome", &link[1..]] {
            assert!(check_code(InviteKind::Link, bad).is_err(), "{bad}");
        }
        for good in ["welcome-team", "ABCD-EFGH-JKMN", "abc_12"] {
            assert!(check_code(InviteKind::Code, good).is_ok(), "{good}");
        }
        for bad in [
            "a-b-c-d-e",
            "------",
            "______",
            "welcome team",
            "café-club",
            &"x".repeat(33),
        ] {
            assert!(check_code(InviteKind::Code, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn addresses_are_checked_and_masked() {
        for good in ["sam@example.com", "s.a+m@mail.example.com"] {
            assert!(is_email(good), "{good}");
        }
        for bad in [
            "sam",
            "@example.com",
            "sam@example",
            "a b@example.com",
            "a@b@c.d",
            "a@.com",
        ] {
            assert!(!is_email(bad), "{bad}");
        }
        assert_eq!(mask_email("jane@example.com"), "j***@example.com");
    }
}
