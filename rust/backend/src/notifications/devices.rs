//! The devices that can be woken. Each belongs to one session and goes with it.
use super::push::{self, Kind, Push};
use crate::{
    Answer, Caller, Ctx, Error, Handle, Result, State, View, http::Body, limit, stored_id,
};
use aulora_api::{
    Id,
    notifications::{
        Devices, PushDevice, PushKeys, PushTarget, RegisterDevice, Registered, RevokeDevice,
    },
};
use aulora_crypto::Context;
use aulora_web_push::Recipient;
use axum::{Json, extract::State as Shared};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use sha2::{Digest, Sha256};

const MAX_ENDPOINT: usize = 2048;
/// What the relay accepts.
const MAX_TOKEN: usize = 512;
const MAX_PLATFORM: usize = 40;
/// Accounts at one server that a phone can have beside the one that registers.
const MAX_BESIDE: usize = 50;
pub(super) const ADDRESS: &str = "push.address";

/// Bound to the device, so that a copied row wakes nobody.
pub(super) fn context(device: &str) -> Context {
    Context::new(ADDRESS).record(device)
}

fn token(token: String, kind: Kind) -> Result<(Kind, String)> {
    let valid =
        (1..=MAX_TOKEN).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic());
    // It becomes a part of an address at Apple.
    if valid && !token.contains(['/', '?', '#', '%', '\\']) {
        Ok((kind, token))
    } else {
        Err(Error::invalid("That isn't a push token."))
    }
}

fn endpoint(push: &Push, url: String, kind: Kind, max: usize) -> Result<(Kind, String)> {
    // Something else could follow in what is stored.
    let is_plain = url.bytes().all(|byte| byte.is_ascii_graphic());
    if url.len() <= max && is_plain && push.takes(kind, &url) {
        Ok((kind, url))
    } else {
        Err(Error::invalid(
            "A push address must be a public https address.",
        ))
    }
}

/// Finds an address without opening the others.
pub(super) fn digest(kind: Kind, address: &str) -> Vec<u8> {
    Sha256::digest(format!("{}:{address}", kind.name())).to_vec()
}

/// How to wake it, and where, and what seals a push for it. A browser's keys aren't kept,
/// because it gets only empty ones.
fn target(push: &Push, target: PushTarget) -> Result<(Kind, String, Option<Recipient>)> {
    let (kind, address) = match target {
        PushTarget::Web { endpoint: url, .. } => endpoint(push, url, Kind::Web, MAX_ENDPOINT),
        PushTarget::Ios { token: text } => token(text, Kind::Ios),
        PushTarget::Android { token: text } => token(text, Kind::Android),
        PushTarget::UnifiedPush {
            endpoint: url,
            keys,
        } => {
            let (kind, url) = endpoint(push, url, Kind::UnifiedPush, MAX_TOKEN)?;
            let parse = |keys: PushKeys| {
                let keys = Recipient::parse(&keys.p256dh, &keys.auth);
                keys.ok_or_else(|| Error::invalid("Those aren't the keys for a push."))
            };
            return Ok((kind, url, keys.map(parse).transpose()?));
        }
    }?;
    Ok((kind, address, None))
}

pub(super) async fn register(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<RegisterDevice>,
) -> Result<Json<Registered>> {
    let push = {
        let mut db = state.pool().acquire().await?;
        let key = format!("push.device:{}", caller.user);
        limit::take(&mut db, state.now(), &key, 30, 10).await?;
        Push::load(&state, &mut db).await?
    };
    let platform = wire.platform.trim().to_owned();
    if platform.is_empty()
        || platform.len() > MAX_PLATFORM
        || !platform.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Error::invalid("That isn't a platform."));
    }
    if wire.beside.len() > MAX_BESIDE {
        return Err(Error::invalid("Those are too many accounts on one phone."));
    }
    let (kind, address, keys) = target(&push, wire.target)?;
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    // Holds the session, so that signing out can't miss a device that is just
    // being added.
    caller.again(ctx.db(), now, true).await?;
    // The same address with other keys is still the same phone.
    let hash = digest(kind, &address);
    let address = push::stored(address, keys.as_ref());
    // A browser has one session, and the app in it knows of no other.
    let beside = if kind == Kind::Web {
        vec![]
    } else {
        wire.beside
    };
    let place = (kind, address.as_str(), hash);
    let device = save(&mut ctx, &caller, &platform, place, &beside).await?;
    ctx.commit().await?;
    Ok(Json(Registered { device }))
}

/// `beside` are the devices of other accounts on the same phone, which keep the address too.
async fn save(
    ctx: &mut Ctx,
    caller: &Caller,
    platform: &str,
    (kind, address, hash): (Kind, &str, Vec<u8>),
    beside: &[Id],
) -> Result<Id> {
    let now = ctx.now;
    for lock in [
        format!("push.session:{}", caller.session),
        format!("push.address:{}", URL.encode(&hash)),
    ] {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 610))")
            .bind(lock)
            .execute(ctx.db())
            .await?;
    }
    // A device keeps its address when someone else signs in, and also when the same person
    // signs in again. So the address goes to the newest session, and to those whom the phone
    // names itself. Whoever left it without the server hearing of it, such as without a
    // network, isn't among them, and their news never wake the device of another person.
    let known: Option<String> = sqlx::query_scalar(
        "SELECT id FROM devices WHERE user_id = $1 AND (address_hash = $2 OR session_id = $3)
         ORDER BY address_hash IS NOT DISTINCT FROM $2 DESC LIMIT 1",
    )
    .bind(caller.user.as_str())
    .bind(&hash)
    .bind(caller.session.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let device = known
        .map(stored_id)
        .transpose()?
        .unwrap_or_else(|| ctx.new_id());
    let beside: Vec<&str> = beside.iter().map(Id::as_str).collect();
    sqlx::query(
        "DELETE FROM devices WHERE id <> $3
         AND (session_id = $2 OR (address_hash = $1 AND NOT id = ANY($4)))",
    )
    .bind(&hash)
    .bind(caller.session.as_str())
    .bind(device.as_str())
    .bind(beside)
    .execute(ctx.db())
    .await?;
    let sealed = ctx
        .state
        .keys()
        .seal_string(&context(device.as_str()), address)
        .map_err(anyhow::Error::from)?;
    sqlx::query(
        "INSERT INTO devices (id, user_id, session_id, platform, kind, address, address_hash,
            created_at, seen_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)
         ON CONFLICT (id) DO UPDATE SET session_id = $3, platform = $4, kind = $5, address = $6,
            address_hash = $7, seen_at = $8",
    )
    .bind(device.as_str())
    .bind(caller.user.as_str())
    .bind(caller.session.as_str())
    .bind(platform)
    .bind(kind.name())
    .bind(sealed)
    .bind(hash)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(device)
}

impl Handle for RevokeDevice {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        let done = sqlx::query("DELETE FROM devices WHERE id = $1 AND user_id = $2")
            .bind(self.device.as_str())
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
        match done.rows_affected() {
            0 => Err(Error::not_found()),
            _ => Ok(()),
        }
    }
}

type Row = (
    String,
    String,
    Option<String>,
    i64,
    i64,
    Option<String>,
    bool,
);

impl Answer for Devices {
    async fn run(self, view: &mut View) -> Result<Vec<PushDevice>> {
        let caller = view.caller.clone();
        sqlx::query_as::<_, Row>(
            "SELECT d.id, d.platform, s.device, d.created_at, d.seen_at, d.session_id,
                d.kind IS NOT NULL AND d.session_id IS NOT NULL
             FROM devices d LEFT JOIN sessions s ON s.id = d.session_id
             WHERE d.user_id = $1 ORDER BY d.seen_at DESC, d.id LIMIT 200",
        )
        .bind(caller.user.as_str())
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(|(id, platform, name, created_at, seen_at, session, push)| {
            Ok(PushDevice {
                id: stored_id(id)?,
                platform,
                name: name.filter(|name| !name.is_empty()),
                created_at,
                seen_at,
                current: session.as_deref() == Some(caller.session.as_str()),
                push,
            })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Env;

    #[test]
    fn an_address_from_a_client_cannot_lead_inside() {
        let push = Push::of(&Env::default(), "https://team.example");
        let target = |target| super::target(&push, target);
        let web = |endpoint: &str| PushTarget::Web {
            endpoint: endpoint.into(),
            keys: None,
        };
        let unified = |endpoint: &str| PushTarget::UnifiedPush {
            endpoint: endpoint.into(),
            keys: None,
        };
        assert!(target(web("https://push.example.com/a")).is_ok());
        assert!(target(unified("https://push.example.com/a")).is_ok());
        for bad in [
            "http://push.example.com/a",
            "https://127.0.0.1/a",
            "https://169.254.169.254/latest",
            "https://[fd00::1]/a",
            "https://postgres/a",
            // Nobody writes their own second line into what is stored.
            "https://push.example.com/a\nb c",
        ] {
            assert!(target(web(bad)).is_err(), "{bad}");
            assert!(target(unified(bad)).is_err(), "{bad}");
        }
        let long = format!("https://push.example.com/{}", "a".repeat(MAX_ENDPOINT));
        assert!(target(web(&long)).is_err());
        for bad in ["", "a b", "../../3/device/x", "a?b", "é", &"a".repeat(513)] {
            let ios = PushTarget::Ios { token: bad.into() };
            assert!(target(ios).is_err(), "{bad}");
        }
        // Only what the operator listed may be at home, and only for UnifiedPush.
        let env = Env::new([("UNIFIEDPUSH_ALLOWED_HOSTS", "ntfy.home:8080")]);
        let listed = Push::of(&env, "https://team.example");
        let home = "http://ntfy.home:8080/up";
        assert!(super::target(&listed, unified(home)).is_ok());
        assert!(super::target(&listed, web(home)).is_err());
        assert!(target(unified(home)).is_err());
        let android = PushTarget::Android {
            token: "abc:DEF-1_2".into(),
        };
        assert!(target(android).is_ok());
    }

    #[test]
    fn keys_that_seal_nothing_are_refused() {
        let push = Push::of(&Env::default(), "https://team.example");
        let recipient = aulora_web_push::Receiver::new().unwrap().recipient();
        let with = |p256dh: String, auth: String| {
            let phone = PushTarget::UnifiedPush {
                endpoint: "https://push.example.com/a".into(),
                keys: Some(PushKeys { p256dh, auth }),
            };
            super::target(&push, phone).map(|(_, _, keys)| keys.is_some())
        };
        let (p256dh, auth) = (recipient.p256dh(), recipient.auth());
        assert!(matches!(with(p256dh.clone(), auth.clone()), Ok(true)));
        assert!(with("synthetic".into(), auth).is_err());
        assert!(with(p256dh, "synthetic".into()).is_err());
    }
}
