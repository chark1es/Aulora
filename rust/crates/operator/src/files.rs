//! The files of a deployment, built into every program that may need them. An
//! update takes them from the new version's image, which a signature names.
use crate::{env_file::write_private, host::Machine};
use anyhow::{Context, ensure};
use std::{collections::BTreeMap, path::Path};

const FILES: [(&str, &str); 1] = [("compose.yaml", include_str!("../../../deploy/compose.yaml"))];

pub type Files = BTreeMap<String, String>;

pub fn bundled() -> Files {
    FILES
        .iter()
        .map(|(name, text)| (name.to_string(), text.to_string()))
        .collect()
}

pub fn json() -> String {
    serde_json::to_string(&bundled()).expect("text is JSON")
}

pub fn parse(json: &str) -> anyhow::Result<Files> {
    let files: Files = serde_json::from_str(json).context("the image has no deployment files")?;
    let known = |name: &String| FILES.iter().any(|(ours, _)| ours == name);
    ensure!(
        files.contains_key("compose.yaml") && files.keys().all(known),
        "this release needs a newer auloractl. Download it from the release page"
    );
    Ok(files)
}

/// The files that belong to this tools image. Nothing of ours reaches the container, and it
/// reaches nothing.
pub fn of_image(machine: &dyn Machine, tools: &str) -> anyhow::Result<Files> {
    let run = ["run", "--rm", "--network", "none", "--read-only"];
    parse(&machine.docker(&[&run[..], &[tools, "files"]].concat(), None)?)
}

pub fn write(files: &Files, folder: &Path) -> anyhow::Result<()> {
    for (name, text) in files {
        write_private(&folder.join(name), text.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_names_are_written() {
        assert_eq!(parse(&json()).unwrap(), bundled());
        assert!(parse(r#"{"compose.yaml":"x","../../.ssh/authorized_keys":"y"}"#).is_err());
        assert!(parse("{}").is_err());
        // Built on Windows or not, they end up in Linux containers.
        assert!(bundled().values().all(|text| !text.contains('\r')));
    }
}
