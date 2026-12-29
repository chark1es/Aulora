//! The sign-ins, sealed with a key that Android's key store never gives out. Whoever
//! copies the file can't open it, not even with this app on another phone.

use std::{
    fs,
    io::{ErrorKind, Write as _},
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use aulora_account::{Kept, Left, Saved, Unopened, thread};
use aulora_api::Id;
use aulora_api_client::Secret;
use jni::{
    Env,
    errors::{Error, Result},
    objects::{JCharArray, JObjectArray, JString},
    refs::Reference as _,
    sys::jint,
};

use super::with_env;
use crate::android::*;

const STORE: &str = "AndroidKeyStore";
const KEY: &str = "aulora.accounts.v1";
const CIPHER: &str = "AES/GCM/NoPadding";
/// Sealed with it, so that a file of another kind can't pass for this one.
const PURPOSE: &[u8] = b"aulora accounts v1";
const OWN: Sealing = Sealing {
    key: KEY,
    purpose: PURPOSE,
};
const TAG_BITS: jint = 128;

// Values of public constants in the Android SDK.
const PURPOSE_ENCRYPT_AND_DECRYPT: jint = 1 | 2;
const ENCRYPT_MODE: jint = 1;
const DECRYPT_MODE: jint = 2;

/// One key in Android's key store, and what it is for. Something that was sealed for
/// another purpose doesn't open.
#[derive(Clone, Copy)]
pub struct Sealing<'a> {
    pub key: &'a str,
    pub purpose: &'a [u8],
}

/// The key store is a service of its own, and can be busy for a moment.
const PAUSES: [Duration; 2] = [Duration::from_millis(150), Duration::from_millis(600)];

pub struct Vault {
    file: Option<PathBuf>,
    /// Whose sign-ins the file holds, as far as this process knows.
    holds: Vec<Kept>,
    left: Option<Left>,
}

/// Where it stands who has signed out, beside the `file`.
pub fn left(file: &Path) -> Left {
    Left::new(file.with_file_name("signed-out"))
}

impl Vault {
    pub fn new(file: Option<PathBuf>) -> Self {
        Self {
            left: file.as_deref().map(left),
            file,
            holds: Vec::new(),
        }
    }
}

impl thread::Vault for Vault {
    fn left(&self) -> Option<&Left> {
        self.left.as_ref()
    }

    fn has(&self, session: &Id) -> bool {
        self.holds.iter().any(|held| held.session == *session)
    }

    fn read(&mut self) -> std::result::Result<Saved, Unopened> {
        let Some(file) = &self.file else {
            return Ok(Saved::default());
        };
        let sealed = match fs::read(file) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Saved::default()),
            sealed => sealed.map_err(|_| Unopened::Busy)?,
        };
        let (nonce, sealed) = split(&sealed).ok_or(Unopened::Lost)?;
        let opened = match patiently(|| with_env(|env| open(env, OWN, nonce, sealed)), is_final) {
            Ok(opened) => opened.ok_or(Unopened::Lost)?,
            Err(thrown) if is_final(&thrown) => return Err(Unopened::Lost),
            Err(_) => return Err(Unopened::Busy),
        };
        let text = String::from_utf8(opened).map_err(|_| Unopened::Lost)?;
        let text = Secret::new(text);
        let saved: Saved = serde_json::from_str(text.expose()).map_err(|_| Unopened::Lost)?;
        self.holds.clone_from(&saved.accounts);
        Ok(saved)
    }

    fn write(&mut self, saved: &Saved) -> bool {
        let Some(file) = &self.file else {
            return false;
        };
        if saved.accounts.is_empty() && saved.visit.is_none() {
            // Without its key, a copy of the file is worth nothing.
            let _ = with_env(|env| forget(env, KEY));
            let is_gone = fs::remove_file(file).is_ok() || !file.exists();
            if is_gone {
                self.holds.clear();
            }
            return is_gone;
        }
        let Ok(text) = serde_json::to_string(saved).map(Secret::new) else {
            return false;
        };
        let sealed = patiently(
            || with_env(|env| seal(env, OWN, text.expose().as_bytes())),
            |_| false,
        );
        if sealed.is_ok_and(|sealed| replace(file, &sealed).is_ok()) {
            self.holds.clone_from(&saved.accounts);
            return true;
        }
        // What the file has is better than nothing, unless it would bring back an account
        // that left this phone.
        let left = |held: &Kept| !saved.accounts.iter().any(|kept| kept.is_same(held));
        if self.holds.iter().any(left) && (fs::remove_file(file).is_ok() || !file.exists()) {
            self.holds.clear();
        }
        false
    }
}

/// Tries again after a pause, unless the reason is `last`.
pub(super) fn patiently<T>(
    mut attempt: impl FnMut() -> std::result::Result<T, Vec<String>>,
    last: impl Fn(&[String]) -> bool,
) -> std::result::Result<T, Vec<String>> {
    for pause in PAUSES {
        match attempt() {
            Err(thrown) if !last(&thrown) => sleep(pause),
            done => return done,
        }
    }
    attempt()
}

/// Whether the key can't be used any more or doesn't fit the file, so that trying again
/// can't help. `UnrecoverableKeyException` isn't here, because Android also throws that when
/// its key store doesn't answer.
pub(super) fn is_final(thrown: &[String]) -> bool {
    let gone = [
        "javax.crypto.AEADBadTagException",
        "android.security.keystore.KeyPermanentlyInvalidatedException",
    ];
    thrown.iter().any(|name| gone.contains(&name.as_str()))
}

/// Never leaves half a file, even if the phone goes off.
pub fn replace(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let part = file.with_extension("part");
    let mut out = fs::File::create(&part)?;
    out.write_all(data)?;
    out.sync_all()?;
    fs::rename(&part, file)
}

/// The nonce, after one byte with its length, and then the rest.
fn join(nonce: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let length = u8::try_from(nonce.len()).ok()?;
    Some([&[length], nonce, sealed].concat())
}

pub fn split(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = data.split_first()?;
    rest.split_at_checked((*length).into())
}

fn store<'local>(env: &mut Env<'local>) -> Result<KeyStore<'local>> {
    let name = env.new_string(STORE)?;
    let store = KeyStore::get_instance(env, &name)?;
    store.load(env, LoadStoreParameter::null())?;
    Ok(store)
}

/// Null if there is none.
fn key<'local>(env: &mut Env<'local>, name: &str) -> Result<Key<'local>> {
    let store = store(env)?;
    let name = env.new_string(name)?;
    store.get_key(env, &name, JCharArray::null())
}

fn new_key<'local>(env: &mut Env<'local>, name: &str) -> Result<SecretKey<'local>> {
    let name = env.new_string(name)?;
    let mode = env.new_string("GCM")?;
    let modes = JObjectArray::<JString>::new(env, 1, &mode)?;
    let padding = env.new_string("NoPadding")?;
    let paddings = JObjectArray::<JString>::new(env, 1, &padding)?;
    let parameters = KeyGenParameterSpecBuilder::new(env, &name, PURPOSE_ENCRYPT_AND_DECRYPT)?
        .set_block_modes(env, &modes)?
        .set_encryption_paddings(env, &paddings)?
        .set_key_size(env, 256)?
        .build(env)?;
    let algorithm = env.new_string("AES")?;
    let provider = env.new_string(STORE)?;
    let generator = KeyGenerator::get_instance(env, &algorithm, &provider)?;
    generator.init(env, &parameters)?;
    generator.generate_key(env)
}

fn cipher<'local>(env: &mut Env<'local>) -> Result<Cipher<'local>> {
    let name = env.new_string(CIPHER)?;
    Cipher::get_instance(env, &name)
}

/// Makes the key if there is none.
pub fn seal(env: &mut Env, by: Sealing, data: &[u8]) -> Result<Vec<u8>> {
    let mut key = key(env, by.key)?;
    if key.is_null() {
        key = new_key(env, by.key)?.into();
    }
    let cipher = cipher(env)?;
    // The key store picks the nonce, a new one each time.
    cipher.start(env, ENCRYPT_MODE, &key)?;
    let purpose = env.byte_array_from_slice(by.purpose)?;
    cipher.bind_to(env, &purpose)?;
    let data = env.byte_array_from_slice(data)?;
    let sealed = cipher.do_final(env, &data)?;
    let nonce = cipher.get_nonce(env)?;
    let nonce = env.convert_byte_array(&nonce)?;
    let sealed = env.convert_byte_array(&sealed)?;
    join(&nonce, &sealed).ok_or(Error::NullPtr("nonce"))
}

/// Nothing if there is no key.
pub fn open(env: &mut Env, by: Sealing, nonce: &[u8], sealed: &[u8]) -> Result<Option<Vec<u8>>> {
    let key = key(env, by.key)?;
    if key.is_null() {
        return Ok(None);
    }
    let nonce = env.byte_array_from_slice(nonce)?;
    let parameters = GcmParameterSpec::new(env, TAG_BITS, &nonce)?;
    let cipher = cipher(env)?;
    cipher.start_with(env, DECRYPT_MODE, &key, &parameters)?;
    let purpose = env.byte_array_from_slice(by.purpose)?;
    cipher.bind_to(env, &purpose)?;
    let sealed = env.byte_array_from_slice(sealed)?;
    let opened = cipher.do_final(env, &sealed)?;
    env.convert_byte_array(&opened).map(Some)
}

/// Without it, whatever was sealed with it is worth nothing.
pub(super) fn forget(env: &mut Env, name: &str) -> Result<()> {
    let store = store(env)?;
    let name = env.new_string(name)?;
    store.delete_entry(env, &name)
}

#[cfg(test)]
mod tests {
    use aulora_account::thread::Vault as _;

    use super::*;

    #[test]
    fn a_sealed_file_comes_apart_as_it_was_put_together() {
        let data = join(&[1, 2, 3], &[4, 5]).unwrap();
        assert_eq!(split(&data), Some((&[1, 2, 3][..], &[4, 5][..])));
        assert_eq!(join(&[0; 256], &[]), None);
        for damaged in [&[][..], &[3, 1, 2]] {
            assert_eq!(split(damaged), None);
        }
    }

    #[test]
    fn a_file_is_replaced_whole() {
        let folder = std::env::temp_dir().join(format!("aulora-vault-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("accounts");
        for data in [&b"first"[..], b"second"] {
            replace(&file, data).unwrap();
            assert_eq!(fs::read(&file).unwrap(), data);
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_phone_without_a_file_starts_empty() {
        let mut nowhere = Vault::new(None);
        assert_eq!(nowhere.read(), Ok(Saved::default()));
        // It says that nothing lasts.
        assert!(!nowhere.write(&Saved::default()));
        let missing = std::env::temp_dir().join("aulora-vault-that-is-not-there");
        assert_eq!(Vault::new(Some(missing)).read(), Ok(Saved::default()));
    }
    #[test]
    fn only_a_reason_that_can_pass_is_worth_another_try() {
        let because = |name: &str| vec![name.to_owned()];
        let busy = "android.security.KeyStoreException";
        let wrong = "javax.crypto.AEADBadTagException";
        for (reason, tries) in [(busy, 3), (wrong, 1)] {
            let mut count = 0;
            let attempt = || -> std::result::Result<(), _> {
                count += 1;
                Err(because(reason))
            };
            assert_eq!(patiently(attempt, is_final), Err(because(reason)));
            assert_eq!(count, tries, "{reason}");
        }
        assert_eq!(patiently(|| Ok(7), is_final), Ok(7));
    }

    /// There is no key store here, so sealing always fails, as on a phone where it is broken.
    #[test]
    fn a_failed_write_keeps_what_is_there_unless_someone_left() {
        let kept = |user: &str| Kept {
            origin: aulora_api_client::Origin::parse("chat.example.org").unwrap(),
            user: Id::new(user).unwrap(),
            session: Id::new("s1").unwrap(),
            token: Secret::new("t0ken"),
            deleting: false,
            lapsed: None,
        };
        let saved = |users: &[&str]| Saved {
            accounts: users.iter().map(|user| kept(user)).collect(),
            visit: None,
        };
        let folder = std::env::temp_dir().join(format!("aulora-sealed-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("accounts");
        fs::write(&file, b"sealed").unwrap();
        let mut vault = Vault::new(Some(file.clone()));
        vault.holds = saved(&["mira"]).accounts;
        assert!(!vault.write(&saved(&["mira", "theo"])));
        assert!(file.exists() && vault.holds.len() == 1);
        assert!(!vault.write(&saved(&["theo"])));
        assert!(!file.exists() && vault.holds.is_empty());
        fs::remove_dir_all(&folder).unwrap();
    }
}
