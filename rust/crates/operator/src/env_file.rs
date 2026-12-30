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

/// A quoted value and what follows it, as Compose reads it: a backslash only
/// keeps the quote from ending the value, and double quotes know escapes too.
/// `None` if there is no quote, or no second one.
fn quoted(text: &str) -> Option<(String, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        if c == quote {
            return Some((value, &text[at + 1..]));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        let (_, next) = chars.next()?;
        match next {
            'n' if quote == '"' => value.push('\n'),
            'r' if quote == '"' => value.push('\r'),
            't' if quote == '"' => value.push('\t'),
            '\\' | '$' if quote == '"' => value.push(next),
            _ if next == quote => value.push(next),
            _ => value.extend(['\\', next]),
        }
    }
    None
}

/// The rest of a line. A comment needs a space before it.
fn unquoted(text: &str) -> &str {
    let line = text.split('\n').next().unwrap_or_default();
    line.split(" #").next().unwrap_or(line).trim()
}

fn write_value(value: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_./:@+=,-".contains(&b);
    if value.bytes().all(plain) {
        value.to_owned()
    } else if !value.contains(['\'', '\n']) && !value.ends_with('\\') {
        // A backslash at the end would keep the quote from ending the value, and
        // Compose would refuse the whole file.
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
        // An editor on Windows writes returns, which Compose would keep.
        let text = text.replace("\r\n", "\n");
        let mut lines = Vec::new();
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            let bare = line.trim_start();
            let bare = bare.strip_prefix("export ").unwrap_or(bare);
            let Some((name, value)) = bare.split_once('=').filter(|(n, _)| is_name(n.trim()))
            else {
                lines.push(Line::Other(line.to_owned()));
                rest = after;
                continue;
            };
            // Quotes can go on over several lines.
            let value = rest[line.len() - value.len()..].trim_start_matches([' ', '\t']);
            let value = match quoted(value) {
                Some((value, left)) => {
                    rest = left.split_once('\n').map_or("", |(_, after)| after);
                    value
                }
                None => {
                    rest = after;
                    unquoted(value).to_owned()
                }
            };
            lines.push(Line::Set(name.trim().to_owned(), value));
        }
        Self { lines }
    }

    /// An empty file if there is none.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("{} can't be read", path.display())),
        }
    }

    /// The last value without spaces around it. An empty one counts as unset.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.exact(name).map(str::trim)
    }

    /// The same as it was given, because spaces can belong to a password.
    pub fn exact(&self, name: &str) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .find_map(|line| match line {
                Line::Set(key, value) if key == name => Some(value.as_str()),
                _ => None,
            })
            .filter(|value| !value.trim().is_empty())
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
    match sync_name(path) {
        // Then it is as safe as this disk allows. What must not rely on that asks `lasts` first.
        Err(e) if is_refused(&e) => Ok(()),
        synced => synced.with_context(|| format!("{} may not be on the disk yet", path.display())),
    }
}

/// Fails if the disk can't promise that the names in this folder survive a power cut.
pub fn lasts(folder: &Path) -> anyhow::Result<()> {
    // NTFS keeps a journal of its names, see `sync_name`.
    #[cfg(not(windows))]
    std::fs::File::open(folder)
        .and_then(|folder| folder.sync_all())
        .with_context(|| {
            format!(
                "the disk with {} can't promise to keep what is written there if the power fails, \
                 as some network disks can't. So this goes no further. Move the installation to a \
                 disk of this machine",
                folder.display()
            )
        })?;
    #[cfg(windows)]
    let _ = folder;
    Ok(())
}

/// Removes a file for good, also if the power fails right afterwards.
pub fn remove(path: &Path) -> anyhow::Result<()> {
    std::fs::remove_file(path).with_context(|| format!("{} can't be removed", path.display()))?;
    #[cfg(unix)]
    if let Err(e) = sync_name(path)
        && !is_refused(&e)
    {
        return Err(e.into());
    }
    Ok(())
}

/// The name of a file is a part of its folder. Until that is on the disk too, a power cut can
/// bring back the old file, or none.
fn sync_name(path: &Path) -> std::io::Result<()> {
    // A folder can't be flushed on Windows. But NTFS writes its changes in order, so with the
    // file everything before it is there.
    #[cfg(windows)]
    let synced = std::fs::OpenOptions::new().write(true).open(path);
    #[cfg(not(windows))]
    let synced = {
        let folder = path.parent().filter(|name| !name.as_os_str().is_empty());
        std::fs::File::open(folder.unwrap_or(Path::new(".")))
    };
    synced?.sync_all()
}

/// Some network disks don't know this for a folder.
fn is_refused(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidInput, Unsupported};
    matches!(e.kind(), InvalidInput | Unsupported)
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
            " spaces around ",
            r"a backslash at the end\",
            r"two of them\\",
            r"it's one at the end\",
            r"C:\new\table's",
            "pa$$word",
            "",
        ];
        for (i, value) in values.iter().enumerate() {
            file.set(&format!("V{i}"), value);
        }
        let read = EnvFile::parse(&file.text());
        for (i, value) in values.iter().enumerate() {
            let expected = Some(*value).filter(|value| !value.is_empty());
            assert_eq!(read.exact(&format!("V{i}")), expected);
        }
        assert_eq!(read.get("V13"), None);
        assert_eq!(read.get("V7"), Some("spaces around"));
        // Compose refuses `'…\'`, and with it every command.
        assert!(!file.text().contains(r"end\'"));
    }

    #[test]
    fn it_reads_what_compose_reads() {
        for (written, value) in [
            ("a'b", "a'b"),
            ("a#b", "a#b"),
            ("a #b", "a"),
            ("'a #b' # why", "a #b"),
            (r"'it\'s'", "it's"),
            (r"'C:\new'", r"C:\new"),
            (r#""a\"b\$c\\d\qe""#, r#"a"b$c\d\qe"#),
            ("\"one\ntwo\" # why", "one\ntwo"),
            // Nothing ends it, so it is no quote.
            ("'a", "'a"),
        ] {
            let read = EnvFile::parse(&format!("export A = {written}\nB=2\n"));
            assert_eq!(read.exact("A"), Some(value), "{written}");
            assert_eq!(read.get("B"), Some("2"), "{written}");
        }
        assert_eq!(EnvFile::parse("A=\nB=2").get("A"), None);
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

    #[test]
    fn a_disk_that_promises_nothing_is_refused() {
        lasts(&std::env::temp_dir()).unwrap();
        // This one is only in the kernel, and says so when it is told to keep something.
        #[cfg(target_os = "linux")]
        {
            let error = lasts(Path::new("/proc/self")).unwrap_err();
            assert!(error.to_string().contains("can't promise"), "{error}");
            let refused = std::fs::File::open("/proc/self").and_then(|folder| folder.sync_all());
            assert!(is_refused(&refused.unwrap_err()));
        }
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
        remove(&path).unwrap();
        assert!(!path.exists() && remove(&path).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
