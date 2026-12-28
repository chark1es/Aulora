//! The list of notes. All of it is one stop for Tab, and the arrow keys go through it. Only
//! the rows in view are drawn.

use std::rc::Rc;

use aulora_api::Id;
use aulora_client_notes::{Order, Which};
use aulora_notebook::Notebook;
use aulora_tokens::Palette;
use aulora_ui_gpui::{
    features::{Host, Place},
    kit,
};
use gpui::{
    AnyElement, App, ClickEvent, FocusHandle, FontWeight, KeyDownEvent, Rgba, Role, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, div, prelude::*, rgb, uniform_list,
};

use crate::{moment, named, route_to};

/// Where a click or a key opens something.
pub(crate) fn place_of(secondary: bool, shift: bool) -> Place {
    if secondary {
        Place::NewTab
    } else if shift {
        Place::OtherPane
    } else {
        Place::Here
    }
}

/// `#rrggbb`, as the server has it.
pub(crate) fn tint(color: &str) -> Option<Rgba> {
    let hex = color.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    u32::from_str_radix(hex, 16).ok().map(rgb)
}

/// The color of a tag. Its name always stands beside it.
pub(crate) fn dot(color: &str, colors: &Palette) -> gpui::Div {
    let color = tint(color).unwrap_or_else(|| kit::color(colors.text_muted));
    div()
        .flex_none()
        .size(kit::space(2))
        .rounded_full()
        .bg(color)
}

pub(crate) struct Row {
    pub id: Id,
    title: SharedString,
    /// The first line, or what the search found.
    detail: SharedString,
    /// When it changed or was made, or that something in it isn't saved.
    mark: SharedString,
    tags: Vec<String>,
    /// All of it, for screen readers.
    spoken: SharedString,
}

/// What the notebook shows now: hits if somebody searches, or else these notes.
pub(crate) fn rows(book: &Notebook, which: &Which) -> Vec<Row> {
    let tag = |id: &Id| {
        let tags = book.places().tags.iter();
        tags.map(|(tag, _)| tag).find(|tag| tag.id == *id)
    };
    let row = |id: &Id, title: &str, detail: &str, archived: bool, time: String| {
        let title = named(title, "note");
        let summary = book.summary(id);
        let tags = summary.into_iter().flat_map(|summary| &summary.tags);
        let tags: Vec<_> = tags.filter_map(tag).collect();
        let unsaved = book.page(id).is_some_and(|page| page.is_unsaved());
        let mark = match (unsaved, archived) {
            (true, _) => "Not saved".to_owned(),
            (false, true) => format!("Archived, {time}"),
            (false, false) => time,
        };
        let mut spoken = format!("{title}, {mark}");
        if !tags.is_empty() {
            let names: Vec<String> = tags.iter().map(|tag| named(&tag.name, "tag")).collect();
            spoken += &format!(", tags: {}", names.join(", "));
        }
        if !detail.is_empty() {
            spoken += &format!(". {detail}");
        }
        Row {
            id: id.clone(),
            title: title.into(),
            detail: detail.to_owned().into(),
            mark: mark.into(),
            tags: tags.iter().map(|tag| tag.color.clone()).collect(),
            spoken: spoken.into(),
        }
    };
    if book.search().text().is_empty() {
        let notes = book.list(which).into_iter();
        notes
            .map(|note| {
                // The times are those that the list goes by.
                let time = if book.order() == Order::Created {
                    format!("Created {}", moment(note.created_at))
                } else {
                    moment(note.updated_at)
                };
                // The archive has no other notes.
                row(&note.id, &note.title, &note.preview, false, time)
            })
            .collect()
    } else {
        let hits = book.search().hits().iter();
        hits.map(|hit| {
            row(
                &hit.id,
                &hit.title,
                &hit.snippet,
                hit.archived,
                moment(hit.updated_at),
            )
        })
        .collect()
    }
}

/// Keep it for as long as the list is on screen.
pub(crate) struct List {
    host: Host,
    rows: Rc<Vec<Row>>,
    /// The note that the arrow keys are on. It stays the same one while the list changes.
    at: Option<Id>,
    scroll: UniformListScrollHandle,
    pub focus: FocusHandle,
}

impl List {
    pub fn new(host: Host, cx: &mut App) -> Self {
        Self {
            host,
            rows: Rc::default(),
            at: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn set(&mut self, rows: Vec<Row>) {
        self.rows = Rc::new(rows);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether it makes a difference what comes first.
    pub fn has_order(&self) -> bool {
        self.rows.len() > 1
    }

    /// Other notes are in it than before, or they have another order.
    pub fn begin_again(&mut self) {
        self.at = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn position(&self) -> usize {
        let at = self.at.as_ref();
        let found = at.and_then(|at| self.rows.iter().position(|row| row.id == *at));
        found.unwrap_or(0)
    }

    /// Whether the key was for the list. Enter opens the note that it is on.
    pub fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut App) -> bool {
        let stroke = &event.keystroke;
        let Some(last) = self.rows.len().checked_sub(1) else {
            return false;
        };
        let at = self.position();
        if stroke.key == "enter" && !event.is_held {
            let place = place_of(stroke.modifiers.secondary(cx), stroke.modifiers.shift);
            self.open(at, place, w, cx);
            return true;
        }
        if stroke.modifiers.modified() {
            return false;
        }
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        let page = (height / kit::space(ROW)).floor().max(1.) as usize;
        let next = match stroke.key.as_str() {
            // The first press only shows where the list is.
            "up" | "down" if self.at.is_none() => 0,
            "up" => at.saturating_sub(1),
            "down" => at + 1,
            "pageup" => at.saturating_sub(page),
            "pagedown" => at + page,
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let next = next.min(last);
        self.at = Some(self.rows[next].id.clone());
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        true
    }

    fn open(&self, at: usize, place: Place, w: &mut Window, cx: &mut App) {
        if let Some(route) = self.rows.get(at).and_then(|row| route_to(&row.id)) {
            self.host.open(&route, place, w, cx);
        }
    }

    /// `name` says which notes these are.
    pub fn show(&self, name: SharedString, cx: &App) -> AnyElement {
        let colors = self.host.colors(cx);
        let (rows, host) = (self.rows.clone(), self.host.clone());
        let (at, count) = (self.position(), rows.len());
        let id = self.host.control_id("notes.list");
        let drawn = uniform_list("rows", count, move |range, _, _| {
            range
                .map(|i| rows[i].show(i, count, i == at, colors, &host))
                .collect()
        });
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::List)
            .aria_label(name)
            .track_focus(&self.focus)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|x| x.border_color(kit::color(colors.focus)))
            .flex_1()
            .min_h_0()
            .w_full()
            .child(drawn.track_scroll(&self.scroll).size_full())
            .into_any_element()
    }
}

/// The height of a row, in steps of four pixels.
const ROW: u16 = 16;

impl Row {
    #[cfg(test)]
    pub fn spoken(&self) -> &str {
        &self.spoken
    }

    fn show(
        &self,
        i: usize,
        count: usize,
        chosen: bool,
        colors: &'static Palette,
        host: &Host,
    ) -> AnyElement {
        let id = host.control_id(&format!("notes.row.{}", self.id));
        let (note, to) = (self.id.clone(), host.clone());
        let tags = self.tags.iter().map(|color| dot(color, colors));
        let tags: Vec<_> = tags.collect();
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::ListItem)
            .aria_label(self.spoken.clone())
            .aria_position_in_set(i + 1)
            .aria_size_of_set(count)
            // The list has the keyboard, and this is where it is.
            .when(chosen, |x| {
                x.aria_active_descendant()
                    .aria_selected(true)
                    .bg(kit::color(colors.surface_2))
            })
            .h(kit::space(ROW))
            .w_full()
            .px_6()
            .py_2()
            .flex()
            .flex_col()
            .justify_center()
            .cursor_pointer()
            .hover(|x| x.bg(kit::color(colors.surface_2)))
            .border_b_1()
            .border_color(kit::color(colors.border))
            .on_click(move |event: &ClickEvent, w, cx| {
                let modifiers = event.modifiers();
                let place = place_of(modifiers.secondary(cx), modifiers.shift);
                if let Some(route) = route_to(&note) {
                    to.open(&route, place, w, cx);
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title.clone()),
                    )
                    .children(tags)
                    .child(
                        div()
                            .flex_none()
                            .text_size(kit::small())
                            .text_color(kit::color(colors.text_muted))
                            .child(self.mark.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_color(kit::color(colors.text_muted))
                    .child(self.detail.clone()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_read_as_the_server_writes_it() {
        assert_eq!(tint("#ff0080"), Some(rgb(0xff0080)));
        for odd in ["ff0080", "#ff008", "#ff00800", "#gg0080", ""] {
            assert_eq!(tint(odd), None, "{odd}");
        }
    }
}
