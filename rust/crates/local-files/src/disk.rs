//! Files on this computer: those that someone adds to a message, and those that they save
//! from one.
use crate::{
    cleaned::{self, Found},
    names, outside, picture,
};
use aulora_account::Bytes;
use aulora_api::attachments::Variant;
use aulora_client_clean::{Kind, RULES, Tells};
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

/// How large a file is and when it last changed.
fn state(about: &Metadata) -> String {
    format!("{}-{}", changed(about), about.len())
}

/// Where the file is, and what it was then. One that has changed since is another file, and
/// its parts must not end up in one upload.
fn source(path: &Path, about: &Metadata) -> Option<String> {
    Some(format!("{}:{}", state(about), path.to_str()?))
}

/// Stands before the source of a file that goes without its place. With other rules the same
/// file has other bytes, and must not end up in one upload with those from before.
fn cleaned_mark() -> String {
    format!("clean{RULES}/")
}

fn find(source: &str) -> Option<(PathBuf, File)> {
    let (then, path) = source.split_once(':')?;
    let file = File::open(path).ok()?;
    let now = state(&file.metadata().ok()?);
    (now == then).then(|| (path.into(), file))
}

/// A file that someone chose to send to others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    /// As others get it: without the place and the camera, if it had those.
    pub picked: Picked,
    /// It may say where it was taken, and that can't be taken out. Ask with
    /// [`WARNING`](crate::WARNING) before anything of it leaves.
    pub asks: bool,
}

/// Looks at a file that someone wants to send to others. It takes out where a photo, a film or
/// a voice was recorded and with what, and makes a small picture of it if it is one. The file
/// itself stays as it is.
///
/// # Errors
///
/// Words for the person.
pub fn pick(path: &Path) -> Result<Chosen, String> {
    let mut picked = look(path)?;
    let (_, mut file) = find(&picked.source).ok_or(NOT_READ)?;
    let asks = match cleaned::look(&mut file).map_err(|_| NOT_READ)? {
        Found::Nothing => false,
        Found::Asks => true,
        Found::Planned(plan) => {
            picked.source = format!("{}{}", cleaned_mark(), picked.source);
            picked.size = plan.size();
            cleaned::keep(&picked.source, plan);
            false
        }
    };
    let small = picture::small(path);
    let size = small.as_ref().map(|small| small.size);
    picked.dimensions = size.map(|(wide, high)| format!("{wide}x{high}"));
    let small = small.and_then(|small| small.bytes);
    picked.thumbnail_size = small.map(|bytes| bytes.len() as u64);
    Ok(Chosen { picked, asks })
}

/// What a file says about where it was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Told {
    Nothing,
    /// It says this, and here is the same file without it.
    This(Kind, Tells, Picked),
    /// It may say so, and that can't be taken out.
    Unsure,
}

/// Looks into a file from [`look`], for a place where people keep their originals. Ask before
/// others can read one that says something. It is slower than `look`, because it reads.
pub fn told(picked: &Picked) -> Told {
    let found = find(&picked.source).map(|(_, mut file)| cleaned::look(&mut file));
    match found {
        Some(Ok(Found::Nothing)) => Told::Nothing,
        Some(Ok(Found::Planned(plan))) => {
            let mut clean = picked.clone();
            clean.source = format!("{}{}", cleaned_mark(), picked.source);
            clean.size = plan.size();
            Told::This(plan.kind(), plan.tells(), clean)
        }
        Some(Ok(Found::Asks) | Err(_)) | None => Told::Unsure,
    }
}

/// Looks at a file without changing anything about it, for a place where someone keeps their own
/// files. It is quick, so it does for many files at once.
///
/// # Errors
///
/// Words for the person.
pub fn look(path: &Path) -> Result<Picked, String> {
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
    let mime = mime(&name).to_owned();
    Ok(Picked {
        source,
        name,
        mime,
        size: about.len(),
        modified: Some(changed(&about)),
        dimensions: None,
        thumbnail_size: None,
    })
}

/// These bytes of a file from [`pick`] or [`look`], by its [`Picked::source`], or of its small
/// picture. Nothing if the file isn't there any more, or is another one.
pub fn read(source: &str, variant: Variant, bytes: Range<u64>) -> Option<Bytes> {
    let original = source.strip_prefix(&cleaned_mark());
    let (path, mut file) = find(original.unwrap_or(source))?;
    let length = usize::try_from(bytes.end.checked_sub(bytes.start)?).ok()?;
    if variant == Variant::Thumbnail {
        // The same file makes the same picture.
        let bytes = picture::small(&path)?.bytes?;
        return (bytes.len() == length).then_some(Bytes(bytes));
    }
    if original.is_some() {
        let found = cleaned::read(source, &mut file, bytes)?;
        return (found.len() == length).then_some(Bytes(found));
    }
    let mut found = vec![0; length];
    file.seek(SeekFrom::Start(bytes.start)).ok()?;
    file.read_exact(&mut found).ok()?;
    Some(Bytes(found))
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
        for name in names(name) {
            let target = folder.join(name);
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
        outside::mark(&self.part);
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
    use crate::tests::Folder;

    #[test]
    fn a_picked_file_is_found_again_until_it_changes() {
        let folder = Folder::new("pick");
        let path = folder.0.join("Notes 1.TXT");
        fs::write(&path, "tiles").unwrap();
        let Chosen { picked, asks } = pick(&path).unwrap();
        assert!(!asks);
        assert_eq!(picked, look(&path).unwrap());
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

    /// A photo with notes in it that name a place.
    fn photo() -> Vec<u8> {
        let mut plain = vec![];
        let picture = image::RgbImage::from_pixel(40, 30, image::Rgb([90, 120, 30]));
        let to = &mut io::Cursor::new(&mut plain);
        picture.write_to(to, image::ImageFormat::Jpeg).unwrap();
        let notes = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\0\0\0\0\0 the boat house";
        let length = u16::try_from(notes.len() + 2).unwrap().to_be_bytes();
        let mut photo = plain[..2].to_vec();
        photo.extend([0xff, 0xe1]);
        photo.extend(length);
        photo.extend(notes);
        photo.extend(&plain[2..]);
        photo
    }

    fn says(bytes: &[u8], words: &[u8]) -> bool {
        bytes.windows(words.len()).any(|some| some == words)
    }

    #[test]
    fn a_photo_goes_without_its_place_and_stays_as_it_is_here() {
        let folder = Folder::new("photo");
        let (path, photo) = (folder.0.join("lake.jpg"), photo());
        fs::write(&path, &photo).unwrap();
        let Chosen { picked, asks } = pick(&path).unwrap();
        assert!(!asks && picked.size < photo.len() as u64);
        assert_eq!(picked.dimensions.as_deref(), Some("40x30"));
        // In parts, as an upload reads it.
        let read = |from: u64, to: u64| {
            let part = read(&picked.source, Variant::Original, from..to);
            part.map(|part| part.0)
        };
        let half = picked.size / 2;
        let mut sent = read(0, half).unwrap();
        sent.extend(read(half, picked.size).unwrap());
        assert!(says(&photo, b"the boat house") && !says(&sent, b"the boat house"));
        assert!(image::load_from_memory(&sent).is_ok());
        assert_eq!(read(half, picked.size + 1), None);
        assert_eq!(fs::read(&path).unwrap(), photo);
        // Somebody's own files are kept as they are.
        assert_eq!(look(&path).unwrap().size, photo.len() as u64);
        // An older version of the app had other rules.
        let old = picked.source.replacen("clean", "clean9", 1);
        assert_eq!(super::read(&old, Variant::Original, 0..1), None);
    }

    #[test]
    fn an_original_says_what_is_in_it_and_has_a_clean_twin() {
        let folder = Folder::new("told");
        let (path, photo) = (folder.0.join("lake.jpg"), photo());
        fs::write(&path, &photo).unwrap();
        let picked = look(&path).unwrap();
        let Told::This(kind, _, clean) = told(&picked) else {
            panic!("nothing was found");
        };
        assert_eq!((kind, clean.name.as_str()), (Kind::Jpeg, "lake.jpg"));
        let all = |one: &Picked| read(&one.source, Variant::Original, 0..one.size).unwrap().0;
        assert_eq!(all(&picked), photo);
        assert!(!says(&all(&clean), b"the boat house"));
        // The twin says nothing.
        fs::write(folder.0.join("clean.jpg"), all(&clean)).unwrap();
        let again = look(&folder.0.join("clean.jpg")).unwrap();
        assert_eq!(told(&again), Told::Nothing);
        // Nobody knows what is in a file that is gone.
        fs::remove_file(&path).unwrap();
        assert_eq!(told(&picked), Told::Unsure);
    }

    #[test]
    fn someone_is_asked_about_what_cant_be_cleaned() {
        let folder = Folder::new("raw");
        let path = folder.0.join("lake.txt");
        // The bytes decide, and not the name.
        let mut raw = b"II*\0\x08\0\0\0".to_vec();
        raw.resize(64, 0);
        fs::write(&path, &raw).unwrap();
        let Chosen { picked, asks } = pick(&path).unwrap();
        assert!(asks);
        // If they agree, it goes as it is.
        let all = read(&picked.source, Variant::Original, 0..64).unwrap();
        assert_eq!(all.0, raw);
    }

    #[test]
    fn a_name_from_anyone_never_replaces_a_file_or_leaves_its_folder() {
        let folder = Folder::new("beside");
        fs::write(folder.0.join("plan.pdf"), "mine").unwrap();
        let mut save = Save::beside(&folder.0, "../plan.pdf").unwrap();
        assert_eq!(save.target(), folder.0.join("plan (2).pdf"));
        // The name is taken from the beginning.
        let other = Save::beside(&folder.0, "plan.pdf").unwrap();
        assert_eq!(other.target(), folder.0.join("plan (3).pdf"));
        drop(other);
        save.write(b"theirs").unwrap();
        save.finish().unwrap();
        assert_eq!(folder.names(), ["plan (2).pdf", "plan.pdf"]);
        assert_eq!(fs::read(folder.0.join("plan.pdf")).unwrap(), b"mine");
        assert_eq!(fs::read(folder.0.join("plan (2).pdf")).unwrap(), b"theirs");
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
