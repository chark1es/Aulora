//! The random data key and the platform key that wraps it.
use crate::{Account, Error, Result, backend::NativeSend, cipher::random};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use std::fmt;
use zeroize::Zeroizing;

/// Encrypts one account's records. Only its wrapped form is stored.
#[derive(Clone)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl DataKey {
    pub(crate) fn generate() -> Result<Self> {
        let mut key = Zeroizing::new([0; 32]);
        random(&mut key[..])?;
        Ok(Self(key))
    }

    /// For providers that unwrap inside platform hardware.
    pub fn from_bytes(bytes: Zeroizing<[u8; 32]>) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// No secure storage, or it's locked. The store runs in memory instead.
    Unavailable(String),
    /// Secure storage works and holds no key for this account.
    Missing,
    /// The key exists but doesn't open this data.
    Rejected,
}

impl From<KeyError> for Error {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::Unavailable(why) => Self::KeyUnavailable(why),
            KeyError::Missing => Self::KeyMissing,
            KeyError::Rejected => Self::WrongKey,
        }
    }
}

/// Protects data keys with a platform key. Android implements this with a
/// non-exportable Keystore key and iOS with a this-device-only Keychain item.
///
/// Calls can block on a system prompt. Don't make them on a UI thread or
/// inside an async runtime's worker.
pub trait KeyProvider: NativeSend {
    /// Creates a new platform key for this account, replacing any earlier one,
    /// and wraps `key` with it. Bind the result to the account.
    fn wrap(&self, account: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError>;

    fn unwrap(&self, account: &Account, wrapped: &[u8]) -> Result<DataKey, KeyError>;

    /// Makes everything wrapped for this account unreadable. Succeeds when the
    /// platform key is already gone.
    fn destroy(&self, account: &Account) -> Result<(), KeyError>;

    /// The same by the account's [`Account::storage_name`], to finish a sign-out that an earlier
    /// run of the app has begun. A provider that names its keys in another way can't.
    fn destroy_named(&self, name: &str) -> Result<(), KeyError> {
        let _ = name;
        let why = "a key can't be found without its account";
        Err(KeyError::Unavailable(why.into()))
    }
}

/// Secure storage that hands secrets back, such as a desktop keyring.
pub trait SecretVault: NativeSend {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError>;
    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError>;
    /// Succeeds when nothing is stored.
    fn delete(&self, name: &str) -> Result<(), KeyError>;
}

/// Wraps data keys with AES-256-GCM under a random key kept in a vault.
pub struct VaultKeys<V>(pub V);

fn aad(account: &Account) -> Aad<Vec<u8>> {
    let mut context = b"aulora storage wrapped key v1".to_vec();
    context.extend(account.context());
    Aad::from(context)
}

fn cipher(secret: &[u8]) -> Result<LessSafeKey, KeyError> {
    UnboundKey::new(&AES_256_GCM, secret)
        .map(LessSafeKey::new)
        .map_err(|_| KeyError::Rejected)
}

impl<V: SecretVault> KeyProvider for VaultKeys<V> {
    fn wrap(&self, account: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
        let failed = |_| KeyError::Unavailable("no system randomness".into());
        let mut secret = Zeroizing::new([0; 32]);
        random(&mut secret[..]).map_err(failed)?;
        let name = account.storage_name();
        self.0.write(&name, &secret[..])?;
        // Some services accept a secret and drop it. Find out before using it.
        if self
            .0
            .read(&name)?
            .is_none_or(|saved| saved[..] != secret[..])
        {
            return Err(KeyError::Unavailable("the key wasn't kept".into()));
        }
        let mut nonce = [0; NONCE_LEN];
        random(&mut nonce).map_err(failed)?;
        let mut sealed = key.bytes().to_vec();
        cipher(&secret[..])?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                aad(account),
                &mut sealed,
            )
            .map_err(|_| KeyError::Rejected)?;
        Ok([&nonce[..], &sealed].concat())
    }

    fn unwrap(&self, account: &Account, wrapped: &[u8]) -> Result<DataKey, KeyError> {
        let secret = self
            .0
            .read(&account.storage_name())?
            .ok_or(KeyError::Missing)?;
        let (nonce, sealed) = wrapped
            .split_at_checked(NONCE_LEN)
            .ok_or(KeyError::Rejected)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| KeyError::Rejected)?;
        let mut sealed = Zeroizing::new(sealed.to_vec());
        let opened = cipher(&secret)?
            .open_in_place(nonce, aad(account), &mut sealed)
            .map_err(|_| KeyError::Rejected)?;
        let mut key = Zeroizing::new([0; 32]);
        if opened.len() != key.len() {
            return Err(KeyError::Rejected);
        }
        key.copy_from_slice(opened);
        Ok(DataKey(key))
    }

    fn destroy(&self, account: &Account) -> Result<(), KeyError> {
        self.destroy_named(&account.storage_name())
    }

    fn destroy_named(&self, name: &str) -> Result<(), KeyError> {
        self.0.delete(name)
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
mod system {
    use super::{KeyError, SecretVault};
    use keyring::{Entry, Error};
    use zeroize::Zeroizing;

    /// macOS Keychain, Windows Credential Manager or Linux Secret Service.
    pub struct SystemVault;

    const SERVICE: &str = "Aulora local storage";

    fn failed(error: Error) -> KeyError {
        // Describe the failure without attached data, which can be the secret.
        KeyError::Unavailable(
            match error {
                Error::PlatformFailure(_) => "the system keyring failed",
                Error::NoStorageAccess(_) => "the system keyring is locked",
                Error::NoDefaultStore => "no system keyring is running",
                Error::Ambiguous(_) => "the system keyring holds duplicate entries",
                _ => "the system keyring rejected the entry",
            }
            .into(),
        )
    }

    impl SecretVault for SystemVault {
        fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
            match Entry::new(SERVICE, name).map_err(failed)?.get_secret() {
                Ok(secret) => Ok(Some(Zeroizing::new(secret))),
                Err(Error::NoEntry) => Ok(None),
                Err(error) => Err(failed(error)),
            }
        }

        fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
            Entry::new(SERVICE, name)
                .and_then(|entry| entry.set_secret(secret))
                .map_err(failed)
        }

        fn delete(&self, name: &str) -> Result<(), KeyError> {
            match Entry::new(SERVICE, name)
                .map_err(failed)?
                .delete_credential()
            {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(error) => Err(failed(error)),
            }
        }
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
pub use system::SystemVault;
