//! The `.env` file next to `compose.yaml`: every secret of the installation.
use anyhow::{Context, bail};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Keeps comments, order and unknown settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvFile {
    lines: Vec<Line>,
}

#[derive(Clone, PartialEq)]
enum Line {
    Set(String, String),
    Other(String),
}

// Values are secrets, so only names are ever printed.
impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Set(name, _) => write!(f, "{name}=[redacted]"),
            Self::Other(_) => f.write_str("#"),
        }
    }
}

/// As Compose reads it: single quotes are literal, and double quotes know
/// escapes.
fn read_value(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return inner.to_owned();
    }
    if let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match (c, if c == '\\' { chars.next() } else { None }) {
                ('\\', Some('n')) => out.push('\n'),
                ('\\', Some(next)) => out.push(next),
                _ => out.push(c),
            }
        }
        return out;
    }
    // A comment needs a space before it.
    raw.split(" #").next().unwrap_or(raw).trim_end().to_owned()
}

fn write_value(value: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_./:@+=,-".contains(&b);
    if value.bytes().all(plain) {
        value.to_owned()
    } else if !value.contains(['\'', '\n']) {
        format!("'{value}'")
    } else {
        let mut out = String::from("\"");
        for c in value.chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\\' | '"' | '$' => {
                    out.push('\\');
                    out.push(c);
                }
                other => out.push(other),
            }
        }
        out.push('"');
        out
    }
}

impl EnvFile {
    pub fn parse(text: &str) -> Self {
        let line = |line: &str| {
            let bare = line.trim();
            let bare = bare.strip_prefix("export ").unwrap_or(bare);
            match bare.split_once('=') {
                Some((name, value)) if is_name(name.trim()) => {
                    Line::Set(name.trim().to_owned(), read_value(value))
                }
                _ => Line::Other(line.to_owned()),
            }
        };
        Self {
            lines: text.lines().map(line).collect(),
        }
    }

    /// An empty file if there is none.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("{} can't be read", path.display())),
        }
    }

    /// The last value that isn't empty.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .find_map(|line| match line {
                Line::Set(key, value) if key == name => Some(value.trim()),
                _ => None,
            })
            .filter(|value| !value.is_empty())
    }

    pub fn set(&mut self, name: &str, value: &str) {
        let new = Line::Set(name.into(), value.into());
        let is_it = |line: &Line| matches!(line, Line::Set(key, _) if key == name);
        match self.lines.iter().rposition(is_it) {
            Some(at) => self.lines[at] = new,
            None => self.lines.push(new),
        }
    }

    pub fn note(&mut self, text: &str) {
        self.lines.push(Line::Other(text.into()));
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|line| match line {
            Line::Set(name, _) => Some(name.as_str()),
            Line::Other(_) => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.names().next().is_none()
    }

    pub fn text(&self) -> String {
        let line = |line: &Line| match line {
            Line::Set(name, value) => format!("{name}={}\n", write_value(value)),
            Line::Other(text) => format!("{text}\n"),
        };
        self.lines.iter().map(line).collect()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_private(path, self.text().as_bytes())
    }
}

pub fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.as_bytes()[0].is_ascii_digit()
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn beside(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    path.with_file_name(name)
}

/// Replaces a file at once, and readable only for its owner from the start.
pub fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let new = beside(path);
    // Left by a run that was interrupted.
    let _ = std::fs::remove_file(&new);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(&new)
        .with_context(|| format!("{} can't be written", path.display()))?;
    #[cfg(windows)]
    restrict(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&new, path).with_context(|| format!("{} can't be written", path.display()))?;
    Ok(())
}

/// Leaves only the current user in the file's access list.
#[cfg(windows)]
fn restrict(path: &Path) -> anyhow::Result<()> {
    let user = std::env::var("USERNAME").context("Windows didn't say who you are")?;
    let done = std::process::Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("{user}:F")])
        .stdout(std::process::Stdio::null())
        .status()?;
    if !done.success() {
        bail!("{} couldn't be made private", path.display());
    }
    Ok(())
}

/// Fails if other accounts of this machine can read the file.
pub fn check_private(path: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path)?.permissions());
        if mode & 0o077 != 0 {
            bail!(
                "{} can be read by other accounts. Run: chmod 600 {}",
                path.display(),
                path.display()
            );
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_as_they_were() {
        let mut file = EnvFile::default();
        let values = [
            "plain-1.2_3",
            "with space",
            "$HOME and `id`",
            "it's",
            "\"quoted\" \\ and 'both' $x",
            "two\nlines",
            "a # b",
            "",
        ];
        for (i, value) in values.iter().enumerate() {
            file.set(&format!("V{i}"), value);
        }
        let read = EnvFile::parse(&file.text());
        for (i, value) in values.iter().enumerate() {
            let expected = Some(*value).filter(|value| !value.is_empty());
            assert_eq!(read.get(&format!("V{i}")), expected);
        }
    }

    #[test]
    fn comments_order_and_unknown_settings_stay() {
        let text = "# Mine\nA=1\n\nOTHER='x y'\nB=2 # why\n";
        let mut file = EnvFile::parse(text);
        assert_eq!(file.get("B"), Some("2"));
        file.set("A", "3");
        file.set("C", "4");
        assert_eq!(file.text(), "# Mine\nA=3\n\nOTHER='x y'\nB=2\nC=4\n");
        assert!(!format!("{file:?}").contains("x y"));
        // From an editor on Windows. Compose would keep the return in the value.
        let windows = EnvFile::parse("A=1\r\n# Mine\r\nB='x y'\r\n");
        assert_eq!(windows.text(), "A=1\n# Mine\nB='x y'\n");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private_and_replaced_at_once() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("auloractl-env-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(".env");
        std::fs::write(&path, "A=1").unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
        assert!(check_private(&path).is_err());
        let mut file = EnvFile::load(&path).unwrap();
        file.set("SECRET", "x");
        file.save(&path).unwrap();
        check_private(&path).unwrap();
        assert_eq!(EnvFile::load(&path).unwrap().get("SECRET"), Some("x"));
        assert!(!beside(&path).exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
