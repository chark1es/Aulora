//! What differs between two texts, line by line. Only the lines in view are drawn.

use std::rc::Rc;

use aulora_client_notes::Kind;
use aulora_notebook::{Compared, Row, words};
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit};
use gpui::{
    AnyElement, App, FocusHandle, KeyDownEvent, ListAlignment, ListState, Role, SharedString, div,
    list, prelude::*, px,
};

/// Keep it for as long as the comparison is on screen.
pub(crate) struct Compare {
    id: SharedString,
    label: SharedString,
    /// Both titles, if they differ.
    title: Option<(String, String)>,
    rows: Rc<Vec<Row>>,
    list: ListState,
    pub focus: FocusHandle,
}

/// A line as a screen reader says it.
pub(crate) fn spoken(row: &Row) -> String {
    match row {
        Row::Line { kind, text } => {
            let text = if text.trim().is_empty() {
                "an empty line"
            } else {
                text.as_str()
            };
            match kind {
                Kind::Same => text.to_owned(),
                Kind::Removed => format!("Removed: {text}"),
                Kind::Added => format!("Added: {text}"),
            }
        }
        Row::Skipped(many) => words::skipped(*many),
    }
}

impl Compare {
    pub fn new(id: SharedString, label: &'static str, cx: &mut App) -> Self {
        Self {
            id,
            label: label.into(),
            title: None,
            rows: Rc::default(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The older title and the newer one, or the own one and the other. No row says it.
    pub fn title(&self) -> Option<&(String, String)> {
        self.title.as_ref()
    }

    /// Whether the texts below the titles are the same.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn set(&mut self, compared: Option<&Compared>) {
        self.title = compared.and_then(|compared| compared.title.clone());
        let rows = compared.map(|compared| compared.rows.as_slice());
        let rows = rows.unwrap_or_default();
        if *self.rows != rows {
            self.rows = Rc::new(rows.to_vec());
            self.list.reset(rows.len());
        }
    }

    pub fn show(&self, host: &Host, cx: &App) -> AnyElement {
        let colors = host.colors(cx);
        let (rows, id) = (self.rows.clone(), self.id.clone());
        let drawn = list(self.list.clone(), move |at, _, _| {
            let id = SharedString::from(format!("{id}.{at}"));
            rows.get(at)
                .map_or_else(|| div().into_any_element(), |row| line(id, row, colors))
        });
        let list = self.list.clone();
        div()
            .id(self.id.clone())
            .accessibility_id(self.id.clone())
            .role(Role::List)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|x| x.border_color(kit::color(colors.focus)))
            .size_full()
            .on_key_down(move |event: &KeyDownEvent, w, cx| {
                let page = list.viewport_bounds().size.height - kit::space(10);
                let distance = match event.keystroke.key.as_str() {
                    _ if event.keystroke.modifiers.modified() => return,
                    "up" => -kit::space(10),
                    "down" => kit::space(10),
                    "pageup" => -page,
                    "pagedown" => page,
                    _ => return,
                };
                list.scroll_by(distance);
                w.refresh();
                cx.stop_propagation();
            })
            .child(drawn.size_full())
            .into_any_element()
    }
}

fn line(id: SharedString, row: &Row, colors: &'static Palette) -> AnyElement {
    let (mark, text) = match row {
        Row::Line { kind, text } => {
            let mark = match kind {
                Kind::Same => " ",
                Kind::Removed => "−",
                Kind::Added => "+",
            };
            // An empty line needs its height.
            let text = if text.is_empty() { " " } else { text.as_str() };
            (mark, text.to_owned())
        }
        Row::Skipped(_) => ("⋯", spoken(row)),
    };
    let changed = matches!(row, Row::Line { kind, .. } if *kind != Kind::Same);
    let removed = matches!(row, Row::Line { kind, .. } if *kind == Kind::Removed);
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::ListItem)
        .aria_label(spoken(row))
        .w_full()
        .px_6()
        .flex()
        .gap_2()
        .when(changed, |x| x.bg(kit::color(colors.surface_2)))
        // Never by color alone: the marks say it too.
        .when(removed, |x| x.line_through())
        .when(!changed, |x| x.text_color(kit::color(colors.text_muted)))
        .child(div().flex_none().w(kit::space(3)).child(mark))
        .child(div().flex_1().min_w_0().child(text))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_says_what_happened_to_it() {
        let line = |kind, text: &str| Row::Line {
            kind,
            text: text.into(),
        };
        for (row, words) in [
            (line(Kind::Same, "maps"), "maps"),
            (line(Kind::Removed, "water"), "Removed: water"),
            (line(Kind::Added, " "), "Added: an empty line"),
            (Row::Skipped(1), "One line is the same"),
            (Row::Skipped(12), "12 lines are the same"),
        ] {
            assert_eq!(spoken(&row), words);
        }
    }
}
