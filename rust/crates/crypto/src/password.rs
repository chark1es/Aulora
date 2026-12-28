//! Password hashes. New ones use Argon2id. Hashes that Better Auth wrote for
//! 1.x still verify and are replaced at the next login:
//!
//! ```ignore
//! if password::verify(&stored, &candidate)? {
//!     if password::needs_rehash(&stored) {
//!         store_if_unchanged(&stored, &password::hash(&candidate)?);
//!     }
//! }
//! ```
//!
//! Each call takes tens of milliseconds and megabytes of memory. Run it on a
//! blocking thread, and limit how many run at once.
use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{self, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

/// OWASP's first Argon2id choice: 19 MiB, two passes, one lane.
const MEMORY_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;
const LANES: u32 = 1;
/// Better Auth accepted at most 128 characters.
const MAX_PASSWORD_BYTES: usize = 4096;
/// Bounds the work that a stored hash can ask for.
const MAX_MEMORY_KIB: u32 = 1024 * 1024;
const MAX_PASSES: u32 = 16;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasswordError {
    /// Not a wrong password: the account needs recovery.
    #[error("the stored password hash has an unsupported format")]
    Unsupported,
    #[error("the password is too long")]
    TooLong,
    #[error("the password could not be hashed")]
    Failed,
}

/// Hashes a password for storage as a PHC string.
pub fn hash(password: &str) -> Result<String, PasswordError> {
    let password = normalized(password)?;
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(|_| PasswordError::Failed)?;
    let salt = SaltString::encode_b64(&salt).map_err(|_| PasswordError::Failed)?;
    let params =
        Params::new(MEMORY_KIB, PASSES, LANES, Some(32)).map_err(|_| PasswordError::Failed)?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| PasswordError::Failed)
}

/// Whether `password` matches. An error means that the hash itself is unusable.
pub fn verify(stored: &str, password: &str) -> Result<bool, PasswordError> {
    if stored.starts_with('$') {
        let (hash, _) = argon2id(stored)?;
        return match Argon2::default().verify_password(normalized(password)?.as_bytes(), &hash) {
            Ok(()) => Ok(true),
            Err(password_hash::Error::Password) => Ok(false),
            Err(_) => Err(PasswordError::Unsupported),
        };
    }
    better_auth(stored, &normalized(password)?)
}

/// Whether a verified hash should be replaced by a new [`hash`].
pub fn needs_rehash(stored: &str) -> bool {
    let Ok((_, params)) = argon2id(stored) else {
        return true;
    };
    (params.m_cost(), params.t_cost(), params.p_cost()) != (MEMORY_KIB, PASSES, LANES)
}

fn argon2id(stored: &str) -> Result<(PasswordHash<'_>, Params), PasswordError> {
    let hash = PasswordHash::new(stored).map_err(|_| PasswordError::Unsupported)?;
    let params = Params::try_from(&hash).map_err(|_| PasswordError::Unsupported)?;
    let supported = hash.algorithm == Algorithm::Argon2id.ident()
        && hash.version == Some(Version::V0x13.into())
        && hash.salt.is_some()
        && hash.hash.is_some()
        && params.m_cost() <= MAX_MEMORY_KIB
        && params.t_cost() <= MAX_PASSES
        && params.p_cost() <= MAX_PASSES;
    if supported {
        Ok((hash, params))
    } else {
        Err(PasswordError::Unsupported)
    }
}

/// Better Auth 1.6: `<salt>:<key>` in lowercase hex. The salt goes into scrypt
/// as its hex text, not as the bytes it encodes.
fn better_auth(stored: &str, password: &str) -> Result<bool, PasswordError> {
    let (salt, key) = stored
        .split_once(':')
        .filter(|(salt, key)| lower_hex(salt, 32) && lower_hex(key, 128))
        .ok_or(PasswordError::Unsupported)?;
    let params = scrypt::Params::new(14, 16, 1, 64).map_err(|_| PasswordError::Failed)?;
    let mut derived = Zeroizing::new([0u8; 64]);
    scrypt::scrypt(
        password.as_bytes(),
        salt.as_bytes(),
        &params,
        derived.as_mut_slice(),
    )
    .map_err(|_| PasswordError::Failed)?;
    let expected = hex::decode(key).map_err(|_| PasswordError::Unsupported)?;
    Ok(derived.as_slice().ct_eq(&expected).into())
}

fn lower_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// NFKC, as Better Auth did, so that a password typed on another keyboard or
/// system still matches.
fn normalized(password: &str) -> Result<Zeroizing<String>, PasswordError> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(PasswordError::TooLong);
    }
    // NFKC grows UTF-8 at most elevenfold. Reserving that avoids stray copies.
    let mut text = Zeroizing::new(String::with_capacity(password.len() * 11));
    text.extend(password.nfkc());
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_hashes_verify_and_stay() {
        let stored = hash("correct horse").unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert_ne!(stored, hash("correct horse").unwrap());
        assert_eq!(verify(&stored, "correct horse"), Ok(true));
        assert_eq!(verify(&stored, "correct horsf"), Ok(false));
        assert!(!needs_rehash(&stored));
        // The ligature and the full-width letter normalize to plain text.
        let stored = hash("office a").unwrap();
        assert_eq!(verify(&stored, "o\u{fb03}ce \u{ff41}"), Ok(true));
    }

    /// From the test vectors of the Argon2 reference implementation (test.c).
    #[test]
    fn older_parameters_verify_and_are_replaced() {
        let stored =
            "$argon2id$v=19$m=256,t=2,p=1$c29tZXNhbHQ$nf65EOgLrQMR/uIPnA4rEsF5h7TKyQwu9U1bMCHGi/4";
        assert_eq!(verify(stored, "password"), Ok(true));
        assert_eq!(verify(stored, "Password"), Ok(false));
        assert!(needs_rehash(stored));
    }

    #[test]
    fn unusable_hashes_are_errors() {
        let argon = hash("x").unwrap();
        for stored in [
            String::new(),
            "00:00".into(),
            format!("{}:{}", "0".repeat(32), "A".repeat(128)),
            format!("{}:{}:", "0".repeat(32), "0".repeat(128)),
            argon.replace("argon2id", "argon2i"),
            argon.replace("v=19", "v=16"),
            argon.replace("m=19456", "m=4294967295"),
            argon.replace("t=2", "t=99999"),
            argon[..argon.rfind('$').unwrap()].to_owned(),
        ] {
            assert_eq!(
                verify(&stored, "x"),
                Err(PasswordError::Unsupported),
                "{stored}"
            );
            assert!(needs_rehash(&stored));
        }
        let long = "x".repeat(MAX_PASSWORD_BYTES + 1);
        assert_eq!(hash(&long), Err(PasswordError::TooLong));
        assert_eq!(verify(&argon, &long), Err(PasswordError::TooLong));
    }
}
