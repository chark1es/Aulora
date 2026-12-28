//! Files with a history: the lists that they are in, and one file with its
//! versions. The rules are in `aulora-client-files`, for every client.
#![cfg(target_family = "wasm")]
mod actions;
mod file;
mod google;
mod history;
mod library;
mod lists;
mod paper;
mod passing;
mod saving;
mod search;
mod sheet;

use aulora_api::files::{File, Format};
use aulora_client_files::rights::{Allowed, Rights};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, later};
use aulora_web_workspace::for_members;
use leptos::prelude::*;

pub use actions::dialog;
pub use google::google;
pub use history::versions;
pub use paper::paper;
pub use search::hits;
pub use sheet::sheet;

/// One file is a part of its own beside the lists. `file` is the one that draws
/// [`one`].
pub struct Files {
    pub file: Part,
    pub inside: Inside,
}

/// Parts that only some files need, or that come once somebody opens them.
#[derive(Clone, Copy)]
pub struct Inside {
    /// Documents and presentations, and what reads tables: [`paper()`].
    pub paper: Part,
    /// Tables, which nobody opens together with a document: [`sheet()`].
    pub sheet: Part,
    /// The versions of a file, and two that wait for a decision: [`versions()`].
    pub versions: Part,
    /// Name, place, people and deletion of a file: [`dialog()`].
    pub dialog: Part,
    /// What the search has found: [`hits()`].
    pub hits: Part,
    /// Everything about Google Drive: [`google()`]. Most people never load it.
    pub google: Part,
}

impl Feature for Files {
    fn name(&self) -> &'static str {
        "drive"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Files")
    }
    fn home(&self) -> Route {
        Route::Drive
    }
}

impl View for Files {
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        match place.route.get_untracked() {
            Route::File(_) => later(shell, "File", self.file, Some(place)),
            _ => {
                let inside = self.inside;
                for_members(shell, move || library::library(shell, place, inside))
            }
        }
    }
}

/// Draws one file.
pub fn one(shell: Shell, place: Place, inside: Inside) -> AnyView {
    for_members(shell, move || match place.route.get_untracked() {
        Route::File(id) => file::file(shell, place, id, inside),
        _ => ().into_any(),
    })
}

fn name(file: &File) -> String {
    file.name
        .clone()
        .unwrap_or_else(|| "A file that can't be opened".into())
}

fn size(bytes: i64) -> String {
    aulora_web_attachments::size_text(u64::try_from(bytes).unwrap_or(0))
}

/// Asks the shared rules about this person and this file.
fn may(shell: Shell, file: &File, ask: impl FnOnce(Rights<'_>) -> Allowed) -> bool {
    shell.user().with(|user| {
        user.as_ref()
            .is_some_and(|user| ask(Rights { file, user }).is_ok())
    })
}

/// What a file is, by the ending of its name. The server looks into it and
/// refuses what isn't that. Anything it can't name is taken for text.
fn format(name: &str) -> Format {
    let ending = name.rsplit_once('.').map(|it| it.1.to_ascii_lowercase());
    match ending.as_deref() {
        Some("docx") => Format::Docx,
        Some("xlsx") => Format::Xlsx,
        Some("pptx") => Format::Pptx,
        Some("pdf") => Format::Pdf,
        Some("png") => Format::Png,
        Some("jpg" | "jpeg") => Format::Jpeg,
        Some("gif") => Format::Gif,
        Some("webp") => Format::Webp,
        _ => Format::Text,
    }
}
