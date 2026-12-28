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
/// says nothing. `None` if the server takes no such file. It checks the content itself.
pub fn format(name: &str, mime: &str) -> Option<Format> {
    let ending = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    Some(match ending.as_deref() {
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
        _ => match mime {
            "application/pdf" => Format::Pdf,
            "image/png" => Format::Png,
            "image/jpeg" => Format::Jpeg,
            "image/gif" => Format::Gif,
            "image/webp" => Format::Webp,
            _ if mime.starts_with("text/") => Format::Text,
            _ => return None,
        },
    })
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
        assert_eq!(format("Plan.DOCX", ""), Some(Format::Docx));
        assert_eq!(format("a.b.jpeg", "text/plain"), Some(Format::Jpeg));
        assert_eq!(format("notes.md", ""), Some(Format::Text));
        // Without an ending that says something, the device's word counts.
        assert_eq!(format("README", "text/plain"), Some(Format::Text));
        assert_eq!(format("scan", "application/pdf"), Some(Format::Pdf));
        assert_eq!(format("film.mp4", "video/mp4"), None);
        assert_eq!(format("old.doc", "application/msword"), None);
        for (own, _, ending) in NEW {
            assert_eq!(format(&format!("New.{ending}"), ""), Some(own));
        }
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
