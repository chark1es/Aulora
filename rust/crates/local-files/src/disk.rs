//! Files on this computer: those that someone adds to a message, and those that they save
//! from one.
use crate::picture;
use aulora_account::Bytes;
use aulora_api::attachments::Variant;
use aulora_client_files::words::clean;
use aulora_conversation::Picked;
use std::{
    fs::{self, File, Metadata},
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    ops::Range,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const NO_FILE: &str = "Only files can be sent. Pack a folder into one first.";
const NOT_READ: &str = "This file can’t be read.";
const ODD_NAME: &str = "Aulora can’t remember where this file is, because of its name. Rename it.";

/// What a file is, by its ending. The server looks at the bytes, and believes only those.
fn mime(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map(|it| it.1.to_ascii_lowercase());
    match ending.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("txt" | "log" | "md" | "csv") => "text/plain",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("wav") => "audio/wav",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// When it last changed, in milliseconds.
fn changed(about: &Metadata) -> i64 {
    let since = about.modified().ok();
    let since = since.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |since| since.as_millis() as i64)
}

/// Where the file is, and what it was then. One that has changed since is another file, and
/// its parts must not end up in one upload.
fn source(path: &Path, about: &Metadata) -> Option<String> {
    Some(format!("{}:{}", changed(about), path.to_str()?))
}

fn find(source: &str) -> Option<(PathBuf, File)> {
    let (then, path) = source.split_once(':')?;
    let file = File::open(path).ok()?;
    let now = changed(&file.metadata().ok()?);
    (now.to_string() == then).then(|| (path.into(), file))
}

/// Looks at a file that someone chose.
///
/// # Errors
///
/// Words for the person.
pub fn pick(path: &Path) -> Result<Picked, String> {
    // The dialog can give a relative one, and another start is in another folder.
    let path = std::path::absolute(path).map_err(|_| NOT_READ)?;
    let about = fs::metadata(&path).map_err(|_| NOT_READ)?;
    // Opening a pipe or a device could wait for ever.
    if !about.is_file() {
        return Err(NO_FILE.into());
    }
    File::open(&path).map_err(|_| NOT_READ)?;
    let source = source(&path, &about).ok_or(ODD_NAME)?;
    let name = path.file_name().map(|name| name.to_string_lossy());
    let name = name.unwrap_or_default().into_owned();
    let small = picture::small(&path);
    let mime = mime(&name).to_owned();
    Ok(Picked {
        source,
        name,
        mime,
        size: about.len(),
        modified: Some(changed(&about)),
        dimensions: small
            .as_ref()
            .map(|it| format!("{}x{}", it.size.0, it.size.1)),
        thumbnail_size: small.and_then(|it| it.bytes).map(|it| it.len() as u64),
    })
}

/// These bytes of a file from [`pick`], by its [`Picked::source`], or of its small picture.
/// Nothing if the file isn't there any more, or is another one.
pub fn read(source: &str, variant: Variant, bytes: Range<u64>) -> Option<Bytes> {
    let (path, mut file) = find(source)?;
    let length = usize::try_from(bytes.end.checked_sub(bytes.start)?).ok()?;
    if variant == Variant::Thumbnail {
        // The same file makes the same picture.
        let bytes = picture::small(&path)?.bytes?;
        return (bytes.len() == length).then_some(Bytes(bytes));
    }
    let mut found = vec![0; length];
    file.seek(SeekFrom::Start(bytes.start)).ok()?;
    file.read_exact(&mut found).ok()?;
    Some(Bytes(found))
}

/// Windows takes these for devices, whatever ending they have.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |kind: &str| {
        let number = stem.strip_prefix(kind);
        number.is_some_and(|number| number.chars().count() == 1 && number != "0")
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// A file that is being saved. It has another name until all of it is there, so nobody takes
/// a part of it for the whole.
pub struct Save {
    file: File,
    part: PathBuf,
    target: PathBuf,
    /// An empty file holds the name until then.
    holds: bool,
}

impl Save {
    pub fn begin(target: PathBuf) -> io::Result<Self> {
        let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let name = name.to_string_lossy().into_owned();
        // Another download can be going to the same name.
        for number in 0..100_u32 {
            let part = target.with_file_name(format!("{name}.{number}.part"));
            match File::create_new(&part) {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        part,
                        target,
                        holds: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Into this folder, under a name that nothing there has yet. `name` can come from anyone.
    pub fn beside(folder: &Path, name: &str) -> io::Result<Self> {
        let mut name = clean(name);
        if is_device(&name) {
            name.insert(0, '_');
        }
        let (stem, ending) = name.split_at(name.rfind('.').unwrap_or(name.len()));
        for number in 1..1_000_u32 {
            let target = folder.join(if number == 1 {
                name.clone()
            } else {
                format!("{stem} ({number}){ending}")
            });
            match File::create_new(&target) {
                Ok(_) => {
                    let mut save = Self::begin(target.clone()).inspect_err(|_| {
                        let _ = fs::remove_file(&target);
                    })?;
                    save.holds = true;
                    return Ok(save);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Where it will be.
    pub fn target(&self) -> &Path {
        &self.target
    }

    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)
    }

    /// The person has agreed in the dialog if there was a file with this name.
    pub fn finish(mut self) -> io::Result<()> {
        self.file.sync_all()?;
        fs::rename(&self.part, &self.target)?;
        self.holds = false;
        Ok(())
    }
}

impl Drop for Save {
    /// After [`Self::finish`] there is none any more.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.part);
        if self.holds {
            let _ = fs::remove_file(&self.target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, which goes with the test.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("aulora-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_picked_file_is_found_again_until_it_changes() {
        let folder = Folder::new("pick");
        let path = folder.0.join("Notes 1.TXT");
        fs::write(&path, "tiles").unwrap();
        let picked = pick(&path).unwrap();
        assert_eq!((picked.name.as_str(), picked.size), ("Notes 1.TXT", 5));
        assert_eq!(picked.mime, "text/plain");
        assert!(picked.dimensions.is_none() && picked.thumbnail_size.is_none());
        assert!(find(&picked.source).is_some());
        let part = |range| read(&picked.source, Variant::Original, range);
        assert_eq!(part(1..4), Some(Bytes(b"ile".to_vec())));
        assert_eq!(part(3..9), None);
        assert_eq!(read(&picked.source, Variant::Thumbnail, 0..1), None);
        // The same length, and another time.
        fs::write(&path, "slate").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        file.set_modified(later).unwrap();
        assert!(find(&picked.source).is_none());
        fs::remove_file(&path).unwrap();
        assert!(find(&picked.source).is_none());
        assert_eq!(pick(&path), Err(NOT_READ.into()));
        assert_eq!(pick(&folder.0), Err(NO_FILE.into()));
    }

    #[test]
    fn a_name_from_anyone_never_replaces_a_file_or_leaves_its_folder() {
        let folder = Folder::new("beside");
        let names = || {
            let all = fs::read_dir(&folder.0).unwrap();
            let mut all: Vec<String> = all
                .map(|one| one.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        };
        fs::write(folder.0.join("plan.pdf"), "mine").unwrap();
        let mut save = Save::beside(&folder.0, "../plan.pdf").unwrap();
        assert_eq!(save.target(), folder.0.join("plan (2).pdf"));
        // The name is taken from the beginning.
        let other = Save::beside(&folder.0, "plan.pdf").unwrap();
        assert_eq!(other.target(), folder.0.join("plan (3).pdf"));
        drop(other);
        save.write(b"theirs").unwrap();
        save.finish().unwrap();
        assert_eq!(names(), ["plan (2).pdf", "plan.pdf"]);
        assert_eq!(fs::read(folder.0.join("plan.pdf")).unwrap(), b"mine");
        assert_eq!(fs::read(folder.0.join("plan (2).pdf")).unwrap(), b"theirs");
        for (name, is_one) in [
            ("nul.txt", true),
            ("Com1", true),
            ("COM0", false),
            ("console.log", false),
        ] {
            assert_eq!(is_device(name), is_one, "{name}");
        }
    }

    #[test]
    fn a_saved_file_appears_only_once_it_is_whole() {
        let folder = Folder::new("save");
        let target = folder.0.join("plan.pdf");
        fs::write(&target, "old").unwrap();
        let count = || fs::read_dir(&folder.0).unwrap().count();
        let mut one = Save::begin(target.clone()).unwrap();
        one.write(b"half").unwrap();
        // A second one to the same name has its own.
        let mut other = Save::begin(target.clone()).unwrap();
        other.write(b"whole").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(count(), 3);
        drop(one);
        other.finish().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"whole");
        assert_eq!(count(), 1, "nothing is left over");
    }
}
