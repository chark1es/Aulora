//! Holds the secret that wraps an account's data key. At rest it is encrypted
//! by a WebCrypto key that no script can export.
//!
//! That keeps it out of a copied database's plain bytes. It isn't a system
//! keyring: whoever can run script on this origin, or use this browser
//! profile, can use the key.
use crate::database::{call, failed};
use aulora_storage::{Error, KeyError, Result, SecretVault};
use js_sys::{Array, Object, Reflect, Uint8Array};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use zeroize::Zeroizing;

type Secret = Zeroizing<Vec<u8>>;

#[derive(Default)]
struct State {
    secret: Option<Secret>,
    /// Counts changes, so that a save can tell whether another followed it.
    change: u64,
    saved: u64,
}

/// The store asks synchronously, so this answers from memory. The caller
/// stores [`Vault::unsaved`] together with the cells that depend on it.
#[derive(Clone, Default)]
pub struct Vault(Rc<RefCell<State>>);

impl Vault {
    pub fn load(secret: Option<Secret>) -> Self {
        Self(Rc::new(RefCell::new(State {
            secret,
            ..State::default()
        })))
    }

    /// The change to store: a new secret, or `None` to delete it.
    pub fn unsaved(&self) -> Option<(u64, Option<Secret>)> {
        let state = self.0.borrow();
        (state.saved < state.change).then(|| (state.change, state.secret.clone()))
    }

    pub fn saved(&self, change: u64) {
        let mut state = self.0.borrow_mut();
        state.saved = state.saved.max(change);
    }

    fn replace(&self, secret: Option<Secret>) {
        let mut state = self.0.borrow_mut();
        state.secret = secret;
        state.change += 1;
    }
}

/// An account has one vault of its own, so the name adds nothing.
impl SecretVault for Vault {
    fn read(&self, _: &str) -> Result<Option<Secret>, KeyError> {
        Ok(self.0.borrow().secret.clone())
    }
    fn write(&self, _: &str, secret: &[u8]) -> Result<(), KeyError> {
        self.replace(Some(Zeroizing::new(secret.to_vec())));
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), KeyError> {
        self.replace(None);
        Ok(())
    }
}

fn subtle() -> Result<JsValue, JsValue> {
    let crypto = Reflect::get(&js_sys::global(), &"crypto".into())?;
    Reflect::get(&crypto, &"subtle".into())
}

async fn answer(promise: JsValue) -> Result<JsValue, JsValue> {
    JsFuture::from(promise.dyn_into::<js_sys::Promise>()?).await
}

fn object(fields: &[(&str, &JsValue)]) -> Result<JsValue, JsValue> {
    let object = Object::new();
    for (name, value) in fields {
        Reflect::set(&object, &(*name).into(), value)?;
    }
    Ok(object.into())
}

fn algorithm(nonce: &JsValue, account: &str) -> Result<JsValue, JsValue> {
    object(&[
        ("name", &"AES-GCM".into()),
        ("iv", nonce),
        (
            "additionalData",
            &Uint8Array::from(account.as_bytes()).into(),
        ),
    ])
}

/// Encrypts the secret under a new key. The result can be stored as it is.
pub async fn seal(secret: &[u8], account: &str) -> Result<JsValue> {
    let run = async {
        let subtle = subtle()?;
        let kind = object(&[("name", &"AES-GCM".into()), ("length", &256.into())])?;
        let uses = Array::of2(&"encrypt".into(), &"decrypt".into());
        let arguments = Array::of3(&kind, &JsValue::FALSE, &uses);
        let key = answer(call(&subtle, "generateKey", &arguments)?).await?;
        let nonce: JsValue = Uint8Array::new_with_length(12).into();
        let crypto = Reflect::get(&js_sys::global(), &"crypto".into())?;
        call(&crypto, "getRandomValues", &Array::of1(&nonce))?;
        let plain = Uint8Array::from(secret);
        let arguments = Array::of3(&algorithm(&nonce, account)?, &key, &plain);
        let sealed = answer(call(&subtle, "encrypt", &arguments)?).await;
        plain.fill(0, 0, plain.length());
        object(&[("key", &key), ("nonce", &nonce), ("sealed", &sealed?)])
    };
    run.await.map_err(|e: JsValue| failed(&e))
}

pub async fn open(stored: &JsValue, account: &str) -> Result<Secret> {
    let run = async {
        let part = |name: &str| Reflect::get(stored, &name.into());
        let algorithm = algorithm(&part("nonce")?, account)?;
        let arguments = Array::of3(&algorithm, &part("key")?, &part("sealed")?);
        let plain = answer(call(&subtle()?, "decrypt", &arguments)?).await?;
        let plain = Uint8Array::new(&plain);
        let secret = Zeroizing::new(plain.to_vec());
        plain.fill(0, 0, plain.length());
        Ok(secret)
    };
    run.await.map_err(|_: JsValue| Error::WrongKey)
}
