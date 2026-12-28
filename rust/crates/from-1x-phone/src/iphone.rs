//! A file with every key, and one more for each longer value.
use std::{fs, io, path::Path};

use md5::{Digest as _, Md5};
use serde_json::{Map, Value};

use crate::{Entries, Problem, VOICE, is_sign_in, is_wanted, replace};

const MANIFEST: &str = "manifest.json";

/// Nothing if there is no such file. Any other error can be that nobody has unlocked the phone
/// yet.
fn bytes(path: &Path) -> Result<Option<Vec<u8>>, Problem> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn manifest(folder: &Path) -> Result<Option<Map<String, Value>>, Problem> {
    let Some(bytes) = bytes(&folder.join(MANIFEST))? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| Problem::Damaged)
}

/// The name of the file for a longer value.
pub fn name(key: &str) -> String {
    let hash = Md5::digest(key);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn read(folder: &Path) -> Result<Option<Entries>, Problem> {
    let Some(manifest) = manifest(folder)? else {
        return Ok(None);
    };
    let mut entries = vec![];
    for (key, value) in manifest {
        if !is_wanted(&key) {
            continue;
        }
        let value = match value {
            Value::String(value) => value,
            _ => match bytes(&folder.join(name(&key)))? {
                Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                // Something was chosen for calls, and nobody can read it any more. It can have
                // been that their room is hidden, so it isn't the same as no choice.
                None if key == VOICE => String::new(),
                // 1.x takes a missing file for a missing value too.
                None => continue,
            },
        };
        entries.push((key, value));
    }
    entries.sort();
    Ok(Some(entries))
}

pub fn forget(folder: &Path) -> Result<(), Problem> {
    let Some(mut manifest) = manifest(folder)? else {
        return Ok(());
    };
    if !manifest.keys().any(|key| is_sign_in(key)) {
        return Ok(());
    }
    // The files first. If this ends in between, their names are still known.
    for key in manifest.keys().filter(|key| is_sign_in(key)) {
        match fs::remove_file(folder.join(name(key))) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    manifest.retain(|key, _| !is_sign_in(key));
    let text = serde_json::to_string(&manifest).map_err(io::Error::from)?;
    Ok(replace(folder, MANIFEST, &text)?)
}
