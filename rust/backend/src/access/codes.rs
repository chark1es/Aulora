//! How invite codes are stored: as an HMAC under a secret of this server, so
//! that nobody can try out codes on a copy of the database.
use crate::Result;
use anyhow::{Context as _, anyhow};
use aulora_api::access::normalize_code;
use aulora_crypto::{Context, Keyring, Secret};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::hmac;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

pub(super) const SCOPE: &str = "access.invite-codes";

/// What the secret in `invite_secret` is sealed under.
pub(super) fn context() -> Context {
    Context::new(SCOPE)
}

/// SHA-256 of the normalized code, which is what 1.x stored. Never store it:
/// people choose codes that can be guessed.
pub(super) fn digest(code: &str) -> Vec<u8> {
    Sha256::digest(normalize_code(code).as_bytes()).to_vec()
}

/// The secret that every stored code depends on, and every mark of a ban. It never
/// rotates, because an invite or a ban can outlive any key version. Only its envelope
/// is sealed again.
pub(crate) struct CodeKey(hmac::Key);

impl CodeKey {
    /// `None` until this server has had its first invite or mark. Fails if the secret
    /// is there and can't be opened, which must not look like a wrong code.
    pub(super) async fn load(keys: &Keyring, db: &mut PgConnection) -> Result<Option<Self>> {
        let sealed: Option<String> = sqlx::query_scalar("SELECT sealed FROM invite_secret")
            .fetch_optional(db)
            .await?;
        let Some(sealed) = sealed else {
            return Ok(None);
        };
        let text = keys
            .open_string(&context(), &sealed)
            .context("the secret of the invite codes can't be opened")?;
        let secret = STANDARD
            .decode(Secret::from(text).expose())
            .map(Secret::new)
            .context("the secret of the invite codes is damaged")?;
        Ok(Some(Self::new(&secret)))
    }

    /// Makes the secret if there is none. For whoever stores an invite.
    pub(crate) async fn load_or_make(keys: &Keyring, db: &mut PgConnection) -> Result<Self> {
        if let Some(key) = Self::load(keys, &mut *db).await? {
            return Ok(key);
        }
        let secret = Secret::new(rand::random::<[u8; 32]>().to_vec());
        let sealed = keys
            .seal_string(&context(), &STANDARD.encode(secret.expose()))
            .map_err(anyhow::Error::from)?;
        // Whoever was first decides, also for a second one that waited here.
        sqlx::query("INSERT INTO invite_secret (sealed) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(sealed)
            .execute(&mut *db)
            .await?;
        let made = Self::load(keys, db).await?;
        Ok(made.ok_or_else(|| anyhow!("the secret of the invite codes is missing"))?)
    }

    fn new(secret: &Secret) -> Self {
        Self(hmac::Key::new(hmac::HMAC_SHA256, secret.expose()))
    }

    /// What `ban_marks.mark` holds. Under a key of its own, so that one kind of digest says
    /// nothing about the other.
    pub(super) fn ban_mark(&self, way: &str) -> Vec<u8> {
        let own = hmac::sign(&self.0, b"aulora ban marks");
        let own = hmac::Key::new(hmac::HMAC_SHA256, own.as_ref());
        hmac::sign(&own, way.as_bytes()).as_ref().to_vec()
    }

    /// What `invites.code_mac` holds for a code with this [`digest`]. The
    /// importer calls it with the hash that 1.x stored.
    pub(crate) fn mac(&self, digest: &[u8]) -> Vec<u8> {
        hmac::sign(&self.0, digest).as_ref().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_code_needs_the_secret() {
        let key = |byte: u8| CodeKey::new(&Secret::new(vec![byte; 32]));
        let (one, two) = (key(1), key(2));
        let plain = digest("welcome-team");
        let stored = one.mac(&plain);
        assert_eq!(stored.len(), 32);
        assert_ne!(stored, plain);
        assert_ne!(stored, two.mac(&plain));
        assert_eq!(stored, one.mac(&digest(" WELCOME team ")));
        assert_ne!(stored, one.mac(&digest("welcome-teams")));
        // The marks of bans are apart from the codes, also for the same bytes.
        assert_eq!(one.ban_mark("way"), one.ban_mark("way"));
        assert_ne!(one.ban_mark("way"), two.ban_mark("way"));
        assert_ne!(one.ban_mark("way"), one.mac(b"way"));
    }
}
