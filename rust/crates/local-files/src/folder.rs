//! A whole folder that someone chose.

use std::{
    fs::{self, DirEntry},
    io,
    path::Path,
};

use aulora_conversation::Picked;

use crate::disk::look;

/// So that a wrong click on a whole disk ends soon.
pub const MOST: usize = 2_000;
/// Everything that is looked at for that, also what is left out.
const LOOKED: usize = 50_000;

#[derive(Debug, Default)]
pub struct Walked {
    /// Each with the name of the folder that it lies in, in the order of their names.
    pub files: Vec<(Picked, String)>,
    /// Files that can't be read, by their names.
    pub unread: Vec<String>,
    /// There are more than [`MOST`], and the rest isn't in here.
    pub is_cut: bool,
}

fn is_hidden(entry: &DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const HIDDEN: u32 = 0x2;
        let about = entry.metadata();
        if about.is_ok_and(|about| about.file_attributes() & HIDDEN != 0) {
            return true;
        }
    }
    entry.file_name().to_string_lossy().starts_with('.')
}

/// All files in a folder and in those within it. Links aren't followed, because they can lead
/// anywhere, and hidden ones are left out. A folder that can't be read counts as empty, except
/// for the first one.
pub fn walk(folder: &Path) -> io::Result<Walked> {
    let mut walked = Walked::default();
    let mut looked = 0;
    // Whether the first one can be read at all.
    fs::read_dir(folder)?;
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let mut entries: Vec<DirEntry> = entries.flatten().take(LOOKED).collect();
        entries.sort_by_key(DirEntry::file_name);
        let mut within = vec![];
        for entry in entries {
            looked += 1;
            if walked.files.len() == MOST || looked > LOOKED {
                walked.is_cut = true;
                return Ok(walked);
            }
            // It says what the entry itself is, and not where a link leads.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if is_hidden(&entry) || kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                within.push(path);
            } else if kind.is_file() {
                match look(&path) {
                    Ok(file) => walked.files.push((file, name.clone())),
                    Err(_) => {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        walked.unread.push(name);
                    }
                }
            }
        }
        folders.extend(within.into_iter().rev());
    }
    Ok(walked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_folder_gives_its_files_with_where_they_lie() {
        let folder = Folder::new("walk");
        let inner = folder.0.join("Trip").join("Photos");
        fs::create_dir_all(&inner).unwrap();
        fs::write(folder.0.join("Trip").join("plan.txt"), "a").unwrap();
        fs::write(inner.join("lake.txt"), "bc").unwrap();
        fs::write(inner.join(".hidden"), "no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&folder.0, inner.join("round")).unwrap();
        let walked = walk(&folder.0.join("Trip")).unwrap();
        let files = walked.files.iter();
        let files: Vec<_> = files
            .map(|(file, within)| (file.name.as_str(), file.size, within.as_str()))
            .collect();
        assert_eq!(files, [("plan.txt", 1, "Trip"), ("lake.txt", 2, "Photos")]);
        assert!(!walked.is_cut && walked.unread.is_empty());
        assert!(walk(&folder.0.join("nowhere")).is_err());
    }

    #[test]
    fn a_folder_with_too_many_files_says_so() {
        let folder = Folder::new("many");
        for number in 0..=MOST {
            fs::write(folder.0.join(format!("{number}.txt")), "").unwrap();
        }
        let walked = walk(&folder.0).unwrap();
        assert_eq!((walked.files.len(), walked.is_cut), (MOST, true));
    }
}
