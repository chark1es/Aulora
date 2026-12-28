//! The sign-ins, sealed with a key that Android's key store never gives out. Whoever
//! copies the file can't open it, not even with this app on another phone.

use std::{
    fs,
    io::{ErrorKind, Write as _},
    path::{Path, PathBuf},
};

use aulora_api_client::Secret;
use jni::{
    Env,
    errors::{Error, Result},
    objects::{JCharArray, JObjectArray, JString},
    sys::jint,
};

use super::with_env;
use crate::{android::*, client::Saved};

const STORE: &str = "AndroidKeyStore";
const KEY: &str = "aulora.accounts.v1";
const CIPHER: &str = "AES/GCM/NoPadding";
/// Sealed with it, so that a file of another kind can't pass for this one.
const PURPOSE: &[u8] = b"aulora accounts v1";
const TAG_BITS: jint = 128;

// Values of public constants in the Android SDK.
const PURPOSE_ENCRYPT_AND_DECRYPT: jint = 1 | 2;
const ENCRYPT_MODE: jint = 1;
const DECRYPT_MODE: jint = 2;

pub struct Vault {
    file: Option<PathBuf>,
}

impl Vault {
    pub fn new(file: Option<PathBuf>) -> Self {
        Self { file }
    }

    /// `Err` if there is something that can't be opened, such as after the phone's
    /// secure storage was reset.
    pub fn read(&self) -> std::result::Result<Saved, ()> {
        let Some(file) = &self.file else {
            return Ok(Saved::default());
        };
        let sealed = match fs::read(file) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Saved::default()),
            sealed => sealed.map_err(|_| ())?,
        };
        let (nonce, sealed) = split(&sealed).ok_or(())?;
        let opened = with_env(|env| open(env, nonce, sealed)).ok_or(())?;
        let text = Secret::new(String::from_utf8(opened).map_err(|_| ())?);
        serde_json::from_str(text.expose()).map_err(|_| ())
    }

    /// If it fails, the sign-ins last until the app ends, and nothing is written in the
    /// clear. An earlier file goes either way, because it can hold an ended session.
    pub fn write(&self, saved: &Saved) {
        let Some(file) = &self.file else {
            return;
        };
        let nothing = saved.accounts.is_empty() && saved.visit.is_none();
        let sealed = if nothing {
            // Without its key, a copy of an earlier file is worth nothing.
            let _ = with_env(forget);
            None
        } else {
            serde_json::to_string(saved)
                .ok()
                .map(Secret::new)
                .and_then(|text| with_env(|env| seal(env, text.expose().as_bytes())))
        };
        let written = sealed.is_some_and(|sealed| replace(file, &sealed).is_ok());
        if !written {
            let _ = fs::remove_file(file);
        }
    }
}

/// Never leaves half a file, even if the phone goes off.
fn replace(file: &Path, data: &[u8]) -> std::io::Result<()> {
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

fn split(data: &[u8]) -> Option<(&[u8], &[u8])> {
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
fn key<'local>(env: &mut Env<'local>) -> Result<Key<'local>> {
    let store = store(env)?;
    let name = env.new_string(KEY)?;
    store.get_key(env, &name, JCharArray::null())
}

fn new_key<'local>(env: &mut Env<'local>) -> Result<SecretKey<'local>> {
    let name = env.new_string(KEY)?;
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

fn seal(env: &mut Env, data: &[u8]) -> Result<Vec<u8>> {
    let mut key = key(env)?;
    if key.is_null() {
        key = new_key(env)?.into();
    }
    let cipher = cipher(env)?;
    // The key store picks the nonce, a new one each time.
    cipher.start(env, ENCRYPT_MODE, &key)?;
    let purpose = env.byte_array_from_slice(PURPOSE)?;
    cipher.bind_to(env, &purpose)?;
    let data = env.byte_array_from_slice(data)?;
    let sealed = cipher.do_final(env, &data)?;
    let nonce = cipher.get_nonce(env)?;
    let nonce = env.convert_byte_array(&nonce)?;
    let sealed = env.convert_byte_array(&sealed)?;
    join(&nonce, &sealed).ok_or(Error::NullPtr("nonce"))
}

fn open(env: &mut Env, nonce: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    let key = key(env)?;
    if key.is_null() {
        return Err(Error::NullPtr("key"));
    }
    let nonce = env.byte_array_from_slice(nonce)?;
    let parameters = GcmParameterSpec::new(env, TAG_BITS, &nonce)?;
    let cipher = cipher(env)?;
    cipher.start_with(env, DECRYPT_MODE, &key, &parameters)?;
    let purpose = env.byte_array_from_slice(PURPOSE)?;
    cipher.bind_to(env, &purpose)?;
    let sealed = env.byte_array_from_slice(sealed)?;
    let opened = cipher.do_final(env, &sealed)?;
    env.convert_byte_array(&opened)
}

fn forget(env: &mut Env) -> Result<()> {
    let store = store(env)?;
    let name = env.new_string(KEY)?;
    store.delete_entry(env, &name)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(Vault::new(None).read(), Ok(Saved::default()));
        let missing = std::env::temp_dir().join("aulora-vault-that-is-not-there");
        assert_eq!(Vault::new(Some(missing)).read(), Ok(Saved::default()));
    }
}
