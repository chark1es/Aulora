//! A file with every key, and one more for each longer value.
use std::{fs, io, path::Path};

use md5::{Digest as _, Md5};
use serde_json::{Map, Value};

use crate::{Entries, Problem, VOICE, replace};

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

pub fn read(folder: &Path, wanted: fn(&str) -> bool) -> Result<Option<Entries>, Problem> {
    let Some(manifest) = manifest(folder)? else {
        return Ok(None);
    };
    let mut entries = vec![];
    for (key, value) in manifest {
        if !wanted(&key) {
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

/// Removes every key that `goes`, and puts other values under the `new` ones that are there.
pub fn change(
    folder: &Path,
    goes: &dyn Fn(&str) -> bool,
    new: &[(&str, String)],
) -> Result<(), Problem> {
    let Some(mut manifest) = manifest(folder)? else {
        return Ok(());
    };
    if new.is_empty() && !manifest.keys().any(|key| goes(key)) {
        return Ok(());
    }
    // The files first. If this ends in between, their names are still known.
    for key in manifest.keys().filter(|key| goes(key)) {
        match fs::remove_file(folder.join(name(key))) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    manifest.retain(|key, _| !goes(key));
    let mut in_files = vec![];
    for (key, value) in new {
        match manifest.get_mut(*key) {
            Some(Value::String(own)) => own.clone_from(value),
            Some(_) => in_files.push((key, value)),
            None => {}
        }
    }
    let text = serde_json::to_string(&manifest).map_err(io::Error::from)?;
    replace(folder, MANIFEST, &text)?;
    // These say what else had to go, so they are the last to change.
    for (key, value) in in_files {
        replace(folder, &name(key), value)?;
    }
    Ok(())
}
