//! With what a file is shown, and whether it can be changed there.
use crate::rights::{Refusal, Rights};
use aulora_api::{
    documents::TextKind,
    files::{Format, GoogleKind, Opened, Way},
};

/// What a client is able to do at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Can {
    /// It has editors. Those of 2.0 are in the desktop app.
    pub edit: bool,
    pub pdf: Pdf,
}

/// Who draws the pages of a PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pdf {
    /// The client itself, from the bytes.
    Own,
    /// The server, see [`pages`](crate::pages).
    Server,
    Nobody,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewer {
    Picture,
    Text(TextKind),
    /// CSV, as a table.
    Grid,
    Word,
    Workbook,
    Deck,
    Pages(Pdf),
    /// A player of the client's own, which reads the bytes. It can still turn out that it has none
    /// for what is in there.
    Film,
    Sound,
    /// Only what is said about it, its history, and saving it to disk.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Refused(Refusal),
    /// In the server's words.
    Server(String),
    /// This client has no editor.
    Elsewhere,
    NoPages,
    /// Nothing here can show such a file.
    NoPreview,
}

impl Why {
    pub fn message(&self) -> &str {
        match self {
            Self::Refused(why) => why.message(),
            Self::Server(why) => why,
            Self::Elsewhere => "You can change this file in the desktop app.",
            Self::NoPages => "Pages can't be shown here. Save the file to open it.",
            Self::NoPreview => "Files of this kind have no preview. Save it to open it.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub viewer: Viewer,
    pub edit: bool,
    /// Why not more than that. Say it beside the file.
    pub why: Option<Why>,
    /// Lines and pages can break elsewhere than in the program that it was made with. Say so.
    pub approximate: bool,
    /// Whether the bytes are there to be saved to disk.
    pub bytes: bool,
}

/// How a text is shown, by the ending of its name, as the server's editor does it.
pub fn kind(name: &str) -> TextKind {
    let ending = name.rsplit_once('.').map(|it| it.1.to_ascii_lowercase());
    match ending.as_deref() {
        Some("md" | "markdown") => TextKind::Markdown,
        Some("csv" | "tsv" | "tab") => TextKind::Csv,
        None | Some("" | "txt" | "text" | "log") => TextKind::Text,
        Some(_) => TextKind::Code,
    }
}

fn viewer(format: Format, name: &str, can: Can) -> Viewer {
    match format {
        Format::Docx => Viewer::Word,
        Format::Xlsx => Viewer::Workbook,
        Format::Pptx => Viewer::Deck,
        Format::Pdf if can.pdf == Pdf::Nobody => Viewer::Nothing,
        Format::Pdf => Viewer::Pages(can.pdf),
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => Viewer::Picture,
        Format::Text => match kind(name) {
            TextKind::Csv => Viewer::Grid,
            other => Viewer::Text(other),
        },
        Format::Film => Viewer::Film,
        Format::Sound => Viewer::Sound,
        Format::Other => Viewer::Nothing,
    }
}

/// What a client shows for a file that was opened, and what it offers beside it.
pub fn shown(opened: &Opened, user: &aulora_api::Id, can: Can) -> Shown {
    let file = &opened.file;
    let rights = Rights { file, user };
    let bytes = opened.url.is_some();
    if let Err(why) = rights.read() {
        return Shown {
            viewer: Viewer::Nothing,
            edit: false,
            why: Some(Why::Refused(why)),
            approximate: false,
            bytes,
        };
    }
    let server = || opened.reason.clone().map(Why::Server);
    let name = file.name.as_deref().unwrap_or_default();
    let viewer = match opened.way {
        Way::Unsupported => Viewer::Nothing,
        _ => viewer(file.format, name, can),
    };
    let allowed = opened.way == Way::EditOriginal && rights.edit().is_ok();
    let edit = allowed && can.edit && viewer != Viewer::Nothing;
    let why = match (viewer, edit) {
        (_, true) => None,
        (Viewer::Nothing, _) if opened.way != Way::Unsupported => Some(match file.format {
            Format::Pdf => Why::NoPages,
            _ => Why::NoPreview,
        }),
        // What the server says goes before what this client can't.
        (_, false) if !allowed => server().or(Some(Why::Refused(Refusal::ReadOnly))),
        (_, false) => Some(Why::Elsewhere),
    };
    Shown {
        viewer,
        edit,
        why,
        approximate: matches!(viewer, Viewer::Word | Viewer::Workbook | Viewer::Deck),
        bytes,
    }
}

/// A Google document, which is read and changed in Drive. `can_edit` is what the reading
/// said, see [`view::Google`](crate::view::Google).
pub fn google(document: GoogleKind, can_edit: bool, can: Can) -> Shown {
    let edit = can_edit && can.edit;
    let why = match (can_edit, edit) {
        (_, true) => None,
        (false, _) => Some(Why::Refused(Refusal::ReadOnly)),
        (true, false) => Some(Why::Elsewhere),
    };
    Shown {
        viewer: match document {
            GoogleKind::Document => Viewer::Word,
            GoogleKind::Spreadsheet => Viewer::Workbook,
            GoogleKind::Presentation => Viewer::Deck,
        },
        edit,
        why,
        approximate: true,
        // It has none. A copy of it does.
        bytes: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rights::file;
    use aulora_api::Id;

    const DESKTOP: Can = Can {
        edit: true,
        pdf: Pdf::Own,
    };
    const WEB: Can = Can {
        edit: false,
        pdf: Pdf::Server,
    };

    fn opened(name: &str, format: Format) -> Opened {
        let mut file = file("a");
        (file.name, file.format) = (Some(name.into()), format);
        Opened {
            file,
            way: Way::EditOriginal,
            reason: None,
            url: Some("/v2/files/content/x".into()),
            links: Vec::new(),
            copy_of: None,
        }
    }

    fn of(opened: &Opened, can: Can) -> Shown {
        shown(opened, &Id::new("mira").unwrap(), can)
    }

    #[test]
    fn the_format_and_the_name_choose_the_viewer() {
        for (name, format, expected) in [
            ("a.docx", Format::Docx, Viewer::Word),
            ("a.png", Format::Png, Viewer::Picture),
            ("a.pdf", Format::Pdf, Viewer::Pages(Pdf::Own)),
            ("a.CSV", Format::Text, Viewer::Grid),
            ("README.md", Format::Text, Viewer::Text(TextKind::Markdown)),
            ("notes", Format::Text, Viewer::Text(TextKind::Text)),
            ("main.rs", Format::Text, Viewer::Text(TextKind::Code)),
        ] {
            let found = of(&opened(name, format), DESKTOP);
            assert_eq!((found.viewer, found.edit), (expected, true), "{name}");
            assert_eq!(found.why, None);
        }
    }

    #[test]
    fn a_client_without_editors_says_where_there_are_some() {
        let mut word = opened("a.docx", Format::Docx);
        let found = of(&word, WEB);
        assert_eq!((found.viewer, found.edit), (Viewer::Word, false));
        assert_eq!(found.why, Some(Why::Elsewhere));
        assert!(found.approximate && found.bytes);
        // Whoever may not change it at all doesn't hear of another app.
        word.way = Way::SaveCopy;
        word.file.can_edit = false;
        word.reason = Some("You can read this file, but not change it.".into());
        let server = Some(Why::Server(word.reason.clone().unwrap()));
        assert_eq!(of(&word, WEB).why, server);
        assert_eq!(of(&word, DESKTOP).why, server);
    }

    #[test]
    fn what_cannot_be_shown_can_still_be_saved() {
        let pdf = opened("a.pdf", Format::Pdf);
        assert_eq!(of(&pdf, WEB).viewer, Viewer::Pages(Pdf::Server));
        let nobody = Can {
            pdf: Pdf::Nobody,
            ..WEB
        };
        let found = of(&pdf, nobody);
        assert_eq!(
            (found.viewer, found.why),
            (Viewer::Nothing, Some(Why::NoPages))
        );
        assert!(found.bytes);
        // A film can be played, and nobody changes one here.
        let mut film = opened("a.mp4", Format::Film);
        film.way = Way::View;
        film.reason = Some("A film can't be changed here.".into());
        let found = of(&film, DESKTOP);
        assert_eq!((found.viewer, found.edit), (Viewer::Film, false));
        assert!(found.bytes && matches!(found.why, Some(Why::Server(_))));
        // One that only a newer server knows more of.
        let other = opened("a.blend", Format::Other);
        let found = of(&other, DESKTOP);
        assert_eq!(
            (found.viewer, found.why),
            (Viewer::Nothing, Some(Why::NoPreview))
        );
        assert!(found.bytes && !found.edit);
        let mut lost = opened("a.docx", Format::Docx);
        (lost.file.lost, lost.url, lost.way) = (true, None, Way::Unsupported);
        let found = of(&lost, DESKTOP);
        assert_eq!(found.why, Some(Why::Refused(Refusal::Lost)));
        assert!(!found.bytes && !found.edit);
    }

    #[test]
    fn a_google_document_has_the_viewers_of_an_office_file() {
        let found = google(GoogleKind::Spreadsheet, true, DESKTOP);
        assert_eq!((found.viewer, found.edit), (Viewer::Workbook, true));
        let found = google(GoogleKind::Document, true, WEB);
        assert_eq!((found.edit, found.why), (false, Some(Why::Elsewhere)));
        let found = google(GoogleKind::Document, false, DESKTOP);
        assert_eq!(found.why, Some(Why::Refused(Refusal::ReadOnly)));
    }
}
