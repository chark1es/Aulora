//! What becomes a new file: which format something chosen has, what "New" offers, and names
//! for the files of a whole folder.
use crate::{conflict::name_beside, words::clean};
use aulora_api::files::Format;
use std::collections::BTreeSet;

/// What "New" offers: the format, its label, and the ending of its name.
pub const NEW: [(Format, &str, &str); 5] = [
    (Format::Docx, "Word document", "docx"),
    (Format::Xlsx, "Excel workbook", "xlsx"),
    (Format::Pptx, "PowerPoint presentation", "pptx"),
    (Format::Pdf, "PDF", "pdf"),
    (Format::Text, "Text", "txt"),
];

/// What a chosen file becomes, by its ending, and by what the device says it is if the ending
/// says nothing. The server takes every file and looks at the content itself, so it can become
/// something else there.
pub fn format(name: &str, mime: &str) -> Format {
    let ending = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    match ending.as_deref() {
        Some("docx") => Format::Docx,
        Some("xlsx") => Format::Xlsx,
        Some("pptx") => Format::Pptx,
        Some("pdf") => Format::Pdf,
        Some("png") => Format::Png,
        Some("jpg" | "jpeg") => Format::Jpeg,
        Some("gif") => Format::Gif,
        Some("webp") => Format::Webp,
        Some(
            "txt" | "text" | "log" | "md" | "markdown" | "csv" | "tsv" | "tab" | "json" | "toml"
            | "yaml" | "yml" | "xml" | "html" | "css" | "js" | "ts" | "tsx" | "jsx" | "rs" | "py"
            | "sh" | "sql" | "ini" | "c" | "h" | "cpp" | "java" | "go" | "rb" | "swift" | "kt",
        ) => Format::Text,
        Some("mp4" | "m4v" | "mov" | "webm") => Format::Film,
        Some("mp3" | "m4a" | "wav" | "ogg" | "oga" | "opus" | "flac") => Format::Sound,
        _ => match mime {
            "application/pdf" => Format::Pdf,
            "image/png" => Format::Png,
            "image/jpeg" => Format::Jpeg,
            "image/gif" => Format::Gif,
            "image/webp" => Format::Webp,
            _ if mime.starts_with("text/") => Format::Text,
            _ if mime.starts_with("video/") => Format::Film,
            _ if mime.starts_with("audio/") => Format::Sound,
            _ => Format::Other,
        },
    }
}

/// Whether a chosen file can be a new version of one that has the format `own`. The server judges
/// by the content, so only what is certainly another kind is turned away before it is sent.
pub fn can_replace(own: Format, new: Format) -> bool {
    let is_media = |format| matches!(format, Format::Film | Format::Sound);
    own == new || [own, new].contains(&Format::Other) || is_media(own) && is_media(new)
}

/// What systems leave in folders for themselves. Nobody means these when they choose a folder.
pub fn is_clutter(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(name.as_str(), "thumbs.db" | "desktop.ini" | "ehthumbs.db") || name.starts_with('.')
}

/// With the folder's name a file's own has to stay below what file systems take.
fn short(folder: &str) -> String {
    const MOST: usize = 60;
    let mut end = folder.len().min(MOST);
    while !folder.is_char_boundary(end) {
        end -= 1;
    }
    folder[..end].trim_end().to_owned()
}

/// Names for the files of a whole folder, each given with the folder that it lies in. The
/// server has no folders, so one whose name is taken gets the name of its own folder added,
/// and a number if that isn't enough. Each is as safe as one from [`clean`].
pub fn apart(files: &[(String, String)]) -> Vec<String> {
    let mut taken = BTreeSet::new();
    let mut names = Vec::with_capacity(files.len());
    for (name, folder) in files {
        let name = clean(name);
        let within = match folder.trim() {
            "" => name.clone(),
            folder => name_beside(&name, &short(&clean(folder))),
        };
        let numbered = (2..).map(|number: u32| name_beside(&within, &number.to_string()));
        // Some systems don't tell large letters from small ones.
        let free = [name, within.clone()]
            .into_iter()
            .chain(numbered)
            .find(|name| taken.insert(name.to_lowercase()));
        names.extend(free);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format_is_told_by_the_ending() {
        for (name, mime, wanted) in [
            ("Plan.DOCX", "", Format::Docx),
            ("a.b.jpeg", "text/plain", Format::Jpeg),
            ("notes.md", "", Format::Text),
            // Without an ending that says something, the device's word counts.
            ("README", "text/plain", Format::Text),
            ("scan", "application/pdf", Format::Pdf),
            ("film.mp4", "video/mp4", Format::Film),
            ("Lake.MOV", "", Format::Film),
            ("walk.mkv", "video/x-matroska", Format::Film),
            ("Waves.wav", "", Format::Sound),
            ("old.doc", "application/msword", Format::Other),
            ("Lake.heic", "image/heic", Format::Other),
            ("archive", "", Format::Other),
        ] {
            assert_eq!(format(name, mime), wanted, "{name}");
        }
        for (own, _, ending) in NEW {
            assert_eq!(format(&format!("New.{ending}"), ""), own);
        }
    }

    #[test]
    fn only_what_is_certainly_another_kind_is_no_new_version() {
        use Format::{Docx, Film, Other, Pdf, Sound};
        for (own, new) in [
            (Pdf, Pdf),
            // A voice can come in the container of a film.
            (Sound, Film),
            (Other, Pdf),
            // Its ending says nothing, so the server looks.
            (Film, Other),
        ] {
            assert!(can_replace(own, new), "{own:?} by {new:?}");
        }
        assert!(!can_replace(Pdf, Docx) && !can_replace(Film, Pdf));
    }

    #[test]
    fn a_folder_comes_without_what_the_system_left_there() {
        for name in [".DS_Store", "._Lake.jpg", "Thumbs.db", "desktop.ini"] {
            assert!(is_clutter(name), "{name}");
        }
        assert!(!is_clutter("Lake.db") && !is_clutter("thumbs.db.zip"));
    }

    #[test]
    fn long_names_stay_apart_and_short_enough() {
        let (name, folder) = (format!("{}.pdf", "ä".repeat(300)), "ü".repeat(300));
        let names = apart(&vec![(name, folder); 12]);
        let all: BTreeSet<&String> = names.iter().collect();
        assert_eq!(all.len(), 12);
        assert!(
            names
                .iter()
                .all(|it| it.len() < 255 && it.ends_with(".pdf"))
        );
    }

    #[test]
    fn files_of_a_folder_have_names_of_their_own() {
        let given = [
            ("Plan.docx", "Trip"),
            ("plan.docx", "Summer"),
            ("Plan.docx", "Summer"),
            ("Plan.docx", "Summer"),
            ("Map.png", "Trip"),
            ("Map.png", ""),
        ];
        let given = given.map(|(name, folder)| (name.to_owned(), folder.to_owned()));
        assert_eq!(
            apart(&given),
            [
                "Plan.docx",
                "plan (Summer).docx",
                "Plan (Summer) (2).docx",
                "Plan (Summer) (3).docx",
                "Map.png",
                "Map (2).png",
            ]
        );
    }
}
