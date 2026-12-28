//! What others made that is in the app, with the licences that it came under.

use aulora_notices::Notices;

use crate::view::{Action, Row, Shape, Spot, View};

/// Longer paragraphs are cut at the end of a line, so that a list has small rows.
const LONGEST: usize = 1_500;

pub(crate) fn list(account: u64, notices: &Notices) -> View {
    let rows = notices.parts.iter().enumerate().map(|(at, part)| Row {
        id: at as i64,
        title: part.name.clone(),
        detail: if part.version.is_empty() {
            part.license.clone()
        } else {
            format!("{} · {}", part.version, part.license)
        },
        at: None,
        is_heading: false,
        badge: None,
        tap: Some((Action::OpenLicence(account, at), "Open")),
        ..Row::default()
    });
    screen(
        "Licences".into(),
        Some(Spot::Licences(account)),
        rows.collect(),
    )
}

/// One part, with every text in full. Some have hundreds of paragraphs, so they are rows.
pub(crate) fn page(notices: &Notices, at: usize) -> View {
    let mut rows = vec![];
    let mut add = |title: &str, detail: String, is_heading| {
        rows.push(Row {
            id: rows.len() as i64,
            title: title.to_owned(),
            detail,
            at: None,
            is_heading,
            badge: None,
            tap: None,
            ..Row::default()
        });
    };
    let Some(part) = notices.parts.get(at) else {
        return screen("Licences".into(), None, rows);
    };
    if !part.version.is_empty() {
        add("Version", part.version.clone(), false);
    }
    add("Licence", part.license.clone(), false);
    // Before the texts, because it says whose they are.
    if let Some(note) = &part.note {
        add("About the text", note.clone(), false);
    }
    for (name, text) in notices.texts(part) {
        add(name, String::new(), true);
        for paragraph in paragraphs(text) {
            add("", paragraph, false);
        }
    }
    screen(part.name.clone(), None, rows)
}

/// A text without the indentation that centers its lines on paper.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut open = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            open = false;
            continue;
        }
        match out.last_mut() {
            Some(last) if open && last.len() + line.len() < LONGEST => {
                last.push('\n');
                last.push_str(line);
            }
            _ => out.push(line.to_owned()),
        }
        open = true;
    }
    out
}

fn screen(title: String, spot: Option<Spot>, rows: Vec<Row>) -> View {
    View {
        shape: Shape {
            title,
            text: None,
            fields: vec![],
            buttons: vec![],
            goes_back: true,
            is_list: true,
            spot,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_all_of_its_texts() {
        let notices = Notices::of_this_app();
        let list = list(7, &notices);
        assert_eq!(list.rows.len(), notices.parts.len());
        for (at, part) in notices.parts.iter().enumerate() {
            let page = page(&notices, at);
            assert_eq!(page.shape.title, part.name);
            let has_note = page
                .rows
                .iter()
                .any(|row| Some(&row.detail) == part.note.as_ref());
            assert_eq!(has_note, part.note.is_some());
            let words = |text: &str| -> String { text.split_whitespace().collect() };
            let texts = notices.texts(part);
            let all: String = texts
                .map(|(name, text)| words(name) + &words(text))
                .collect();
            let own = page
                .rows
                .iter()
                .filter(|row| row.is_heading || row.title.is_empty());
            let shown: String = own
                .map(|row| words(&row.title) + &words(&row.detail))
                .collect();
            assert_eq!(shown, all, "{}", part.name);
        }
    }

    #[test]
    fn a_paragraph_keeps_its_lines_and_never_gets_long() {
        let text = "    Title\n\n  One\n  two\n\n\nThree";
        assert_eq!(paragraphs(text), ["Title", "One\ntwo", "Three"]);
        let long = "a line of words\n".repeat(400);
        assert!(paragraphs(&long).iter().all(|one| one.len() <= LONGEST));
    }
}
