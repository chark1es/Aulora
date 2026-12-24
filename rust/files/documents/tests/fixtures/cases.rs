//! Writes an edit's files and what to expect of them, for the checks in
//! `oracle/`, which share no code with the editor.

use std::path::Path;

pub struct Case<'a> {
    pub kind: &'a str,
    pub before: &'a [u8],
    pub after: &'a [u8],
    pub changed: &'a [String],
    pub removed: &'a [String],
    /// What `compare.py` looks for, and extra members for `office.py`.
    pub said: serde_json::Value,
}

pub fn write(root: &Path, name: &str, case: &Case) {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let (before, after) = (
        format!("before.{}", case.kind),
        format!("after.{}", case.kind),
    );
    std::fs::write(folder.join(&before), case.before).unwrap();
    std::fs::write(folder.join(&after), case.after).unwrap();
    let mut said = case.said.clone();
    let fields = said.as_object_mut().unwrap();
    fields.insert("kind".into(), case.kind.into());
    fields.insert("before".into(), before.into());
    fields.insert("after".into(), after.into());
    fields.insert("changed".into(), case.changed.into());
    fields.insert("removed".into(), case.removed.into());
    std::fs::write(folder.join("case.json"), said.to_string()).unwrap();
}
