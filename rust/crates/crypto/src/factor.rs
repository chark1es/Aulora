//! Second factors, sealed with a key version and bound to account and purpose.
use crate::{Context, Error, Keyring, Secret, encoding};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, aead::Aead};
use sha2::{Digest, Sha256};
use std::fmt;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const NONCE_BYTES: usize = 24;

/// What a factor envelope holds. It selects the data key and is authenticated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    TotpSecret,
    BackupCodes,
}

impl Purpose {
    /// The context of one account's factor, for [`crate::reseal`].
    pub fn context(self, account: &str) -> Context {
        let scope = match self {
            Self::TotpSecret => "factor.totp",
            Self::BackupCodes => "factor.backup",
        };
        Context::new(scope).record(account)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FactorError {
    #[error(transparent)]
    Envelope(#[from] Error),
    /// Wrong `BETTER_AUTH_SECRET`, or an altered factor. The format can't tell.
    #[error("the imported factor failed authentication")]
    Legacy,
    #[error("the imported factor uses an unsupported format")]
    Unsupported,
    #[error("the factor's content is malformed")]
    Content,
}

/// The unused backup codes of one account.
pub struct BackupCodes(Vec<Zeroizing<String>>);

impl BackupCodes {
    pub fn new(codes: Vec<String>) -> Self {
        Self(codes.into_iter().map(Zeroizing::new).collect())
    }

    pub fn remaining(&self) -> usize {
        self.0.len()
    }

    /// Removes a code if it is present. Store the re-sealed rest in the
    /// transaction that locked the factor row, so that a code works only once.
    #[must_use]
    pub fn redeem(&mut self, code: &str) -> bool {
        // Compares with every code, so the time doesn't show which one matched.
        let mut found = None;
        for (index, held) in self.0.iter().enumerate() {
            if bool::from(held.as_bytes().ct_eq(code.as_bytes())) {
                found = Some(index);
            }
        }
        found.map(|index| self.0.remove(index)).is_some()
    }

    fn parse(text: &str) -> Result<Self, FactorError> {
        let codes: Vec<String> = serde_json::from_str(text).map_err(|_| FactorError::Content)?;
        Ok(Self::new(codes))
    }

    /// The JSON array that Better Auth stored too.
    fn text(&self) -> Zeroizing<String> {
        let codes: Vec<_> = self
            .0
            .iter()
            .map(|code| Zeroizing::new(encoding::json(code)))
            .collect();
        let size = codes.iter().map(|code| code.len() + 1).sum::<usize>() + 2;
        let mut text = Zeroizing::new(String::with_capacity(size));
        text.push('[');
        for (index, code) in codes.iter().enumerate() {
            if index > 0 {
                text.push(',');
            }
            text.push_str(code);
        }
        text.push(']');
        text
    }

    fn same(&self, other: &Self) -> bool {
        self.text().as_bytes().ct_eq(other.text().as_bytes()).into()
    }
}

impl fmt::Debug for BackupCodes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BackupCodes([redacted]; {})", self.0.len())
    }
}

/// A Better Auth 1.6 `twoFactor` row as 1.x stored it.
#[derive(Clone, Copy)]
pub struct LegacyFactor<'a> {
    pub secret: &'a str,
    pub backup_codes: &'a str,
}

/// Envelopes for the `factors` table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedFactor {
    pub totp_secret: String,
    pub backup_codes: String,
}

impl Keyring {
    pub fn seal_totp_secret(&self, account: &str, secret: &Secret) -> Result<String, FactorError> {
        let text = std::str::from_utf8(secret.expose()).map_err(|_| FactorError::Content)?;
        if text.is_empty() {
            return Err(FactorError::Content);
        }
        Ok(self.seal_string(&Purpose::TotpSecret.context(account), text)?)
    }

    pub fn open_totp_secret(&self, account: &str, sealed: &str) -> Result<Secret, FactorError> {
        Ok(self
            .open_string(&Purpose::TotpSecret.context(account), sealed)?
            .into())
    }

    pub fn seal_backup_codes(
        &self,
        account: &str,
        codes: &BackupCodes,
    ) -> Result<String, FactorError> {
        Ok(self.seal_string(&Purpose::BackupCodes.context(account), &codes.text())?)
    }

    pub fn open_backup_codes(
        &self,
        account: &str,
        sealed: &str,
    ) -> Result<BackupCodes, FactorError> {
        let text =
            Zeroizing::new(self.open_string(&Purpose::BackupCodes.context(account), sealed)?);
        BackupCodes::parse(&text)
    }

    /// Converts an imported factor from `SHA-256(BETTER_AUTH_SECRET)` sealing.
    /// Both values must open, and the new envelopes must open to the same
    /// content, before anything is returned. On an error keep the account's
    /// factor and mark it as needing recovery.
    pub fn convert_factor(
        &self,
        auth_secret: &Secret,
        account: &str,
        legacy: LegacyFactor<'_>,
    ) -> Result<SealedFactor, FactorError> {
        let secret = open_legacy(auth_secret, legacy.secret)?;
        let codes = open_legacy(auth_secret, legacy.backup_codes)?;
        let codes = BackupCodes::parse(
            std::str::from_utf8(codes.expose()).map_err(|_| FactorError::Content)?,
        )?;
        let sealed = SealedFactor {
            totp_secret: self.seal_totp_secret(account, &secret)?,
            backup_codes: self.seal_backup_codes(account, &codes)?,
        };
        let reopened = self.open_totp_secret(account, &sealed.totp_secret)?;
        let same_secret = bool::from(reopened.expose().ct_eq(secret.expose()));
        if !same_secret
            || !self
                .open_backup_codes(account, &sealed.backup_codes)?
                .same(&codes)
        {
            return Err(FactorError::Content);
        }
        Ok(sealed)
    }
}

/// Better Auth's bare format: hex of a 24-byte nonce and XChaCha20-Poly1305
/// output, keyed with the SHA-256 digest of the secret.
fn open_legacy(auth_secret: &Secret, sealed: &str) -> Result<Secret, FactorError> {
    // `$ba$<version>$` needs Better Auth's `secrets` option, which 1.x never set.
    let raw = hex::decode(sealed).map_err(|_| FactorError::Unsupported)?;
    let Some((nonce, data)) = raw.split_at_checked(NONCE_BYTES) else {
        return Err(FactorError::Unsupported);
    };
    // 1.x trimmed the variable before it gave the secret to Better Auth.
    let secret = std::str::from_utf8(auth_secret.expose()).map_err(|_| FactorError::Legacy)?;
    let key = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(encoding::trim(secret))));
    XChaCha20Poly1305::new(key.as_slice().into())
        .decrypt(nonce.into(), data)
        .map(Secret::new)
        .map_err(|_| FactorError::Legacy)
}
