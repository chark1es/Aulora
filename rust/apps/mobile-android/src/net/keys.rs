//! The key of each account's store, sealed with a key of its own that never leaves Android's
//! key store.

use aulora_storage::{Account, DataKey, KeyError, KeyProvider};
use zeroize::Zeroizing;

use super::{
    vault::{Sealing, forget, is_final, open, patiently, seal, split},
    with_env,
};

/// Every account has another key, so that signing out of one makes only its data worthless.
pub struct PhoneKeys;

struct Names {
    key: String,
    purpose: Vec<u8>,
}

impl Names {
    fn new(account: &Account) -> Self {
        // It says nothing about whose it is.
        Self::of(&account.storage_name())
    }

    fn of(name: &str) -> Self {
        Self {
            key: format!("aulora.store.v1.{name}"),
            purpose: format!("aulora store key v1 {name}").into_bytes(),
        }
    }

    fn sealing(&self) -> Sealing<'_> {
        Sealing {
            key: &self.key,
            purpose: &self.purpose,
        }
    }
}

/// The names of what Android threw. None of them holds anything secret.
fn unavailable(thrown: &[String]) -> KeyError {
    let why = thrown.first().map_or("no answer", String::as_str);
    KeyError::Unavailable(format!("Android's key store: {why}"))
}

impl KeyProvider for PhoneKeys {
    fn wrap(&self, account: &Account, key: &DataKey) -> Result<Vec<u8>, KeyError> {
        let names = Names::new(account);
        let wrap = || {
            with_env(|env| {
                // An earlier key belongs to data that is gone.
                forget(env, &names.key)?;
                seal(env, names.sealing(), key.bytes())
            })
        };
        patiently(wrap, |_| false).map_err(|thrown| unavailable(&thrown))
    }

    fn unwrap(&self, account: &Account, wrapped: &[u8]) -> Result<DataKey, KeyError> {
        let names = Names::new(account);
        let (nonce, sealed) = split(wrapped).ok_or(KeyError::Rejected)?;
        let unwrap = || with_env(|env| open(env, names.sealing(), nonce, sealed));
        let opened = match patiently(unwrap, is_final) {
            Ok(Some(opened)) => Zeroizing::new(opened),
            Ok(None) => return Err(KeyError::Missing),
            Err(thrown) if is_final(&thrown) => return Err(KeyError::Rejected),
            Err(thrown) => return Err(unavailable(&thrown)),
        };
        let mut key = Zeroizing::new([0; 32]);
        if opened.len() != key.len() {
            return Err(KeyError::Rejected);
        }
        key.copy_from_slice(&opened);
        Ok(DataKey::from_bytes(key))
    }

    fn destroy(&self, account: &Account) -> Result<(), KeyError> {
        self.destroy_named(&account.storage_name())
    }

    fn destroy_named(&self, name: &str) -> Result<(), KeyError> {
        let names = Names::of(name);
        patiently(|| with_env(|env| forget(env, &names.key)), |_| false)
            .map_err(|thrown| unavailable(&thrown))
    }
}
