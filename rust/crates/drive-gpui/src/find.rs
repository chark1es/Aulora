//! Finding words in what is open. The field and the count are the same for every kind of file, and
//! each view says where the words are and goes there. A PDF has a search of its own, since its
//! words come page by page: see `aulora-pdf-view`.

use std::ops::Range;

use aulora_api::documents::Content;
use aulora_client_edit::{
    find::{Phrase, said, step},
    grid::Area,
};
use aulora_ui_gpui::{Field, kit};
use gpui::{
    Context, Div, FocusHandle, Focusable as _, KeyDownEvent, Modifiers, Role, SharedString,
    Subscription, Window, div, prelude::*,
};

use crate::paper::{Place, Shows};

const FIND: &str = "Find in this file";
const SOME: &str = "Only the cells that were loaded are searched.";
const OTHERS: &str = "“Show all of it” has the others too.";

/// One place that has the words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    /// These bytes of a text that somebody writes.
    Letters(Range<usize>),
    /// This line of a text that is only read.
    Row(usize),
    /// A cell or a line of a document.
    At(Place),
}

/// What somebody looks for in one view.
pub struct Finding {
    field: Field,
    /// What the hits are for.
    words: SharedString,
    pub hits: Vec<Hit>,
    pub at: Option<usize>,
    _follows: Subscription,
}

/// A view in which somebody can look for words.
pub trait Finds: Shows {
    fn finding(&self) -> Option<&Finding>;
    fn finding_mut(&mut self) -> &mut Option<Finding>;
    /// Where the keyboard goes when nobody looks any more.
    fn after_find(&self, cx: &Context<Self>) -> FocusHandle;

    /// Whether the view can show all of a sheet of which only some cells are here.
    fn can_show_all(&self, _: &Context<Self>) -> bool {
        false
    }

    /// Whether there is anything to look through now.
    fn can_find(&self) -> bool {
        self.paper().held.is_some()
    }

    /// Every place in the order of the file.
    fn places(&self, phrase: &Phrase) -> Vec<Hit> {
        self.places_on_paper(phrase)
    }

    /// Those in the tables or the lines that are drawn.
    fn places_on_paper(&self, phrase: &Phrase) -> Vec<Hit> {
        let Some(held) = &self.paper().held else {
            return vec![];
        };
        if matches!(held.content, Content::Grid(_) | Content::Workbook(_)) {
            let cells = phrase.in_tables(&held.tables).into_iter();
            let place = |(table, row, column)| Place::Cell { table, row, column };
            cells.map(|cell| Hit::At(place(cell))).collect()
        } else {
            let lines = phrase.in_lines(&held.lines).into_iter();
            lines.map(|line| Hit::At(Place::Line(line))).collect()
        }
    }

    /// Brings one into view. The keyboard stays where it is.
    fn reveal(&mut self, hit: &Hit, _: &mut Window, cx: &mut Context<Self>) {
        if let Hit::At(place) = hit {
            self.go_to(*place, cx);
        }
    }

    /// Whether the keyboard is in the field. Then no key is for the document.
    fn is_looking(&self, w: &Window, cx: &Context<Self>) -> bool {
        let finding = self.finding();
        finding.is_some_and(|finding| finding.field.focus_handle(cx).is_focused(w))
    }

    /// The document shows where the words are.
    fn mark_hits(&mut self) {
        let place = |hit: &Hit| match hit {
            Hit::At(place) => Some(*place),
            Hit::Letters(_) | Hit::Row(_) => None,
        };
        let (all, at) = self.finding().map_or((vec![], None), |finding| {
            let all = finding.hits.iter().filter_map(place);
            (all.collect(), finding.at)
        });
        self.paper_mut().mark_found(all, at);
    }

    /// Mod+F. Whoever looks already goes back to the field, and can type over what is there.
    fn begin_find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_find() {
            return false;
        }
        if self.finding().is_none() {
            let field = Field::line(self.part("find"), FIND, cx).placeholder(FIND, cx);
            let follows = field.observe(cx, Self::look_again);
            *self.finding_mut() = Some(Finding {
                field,
                words: SharedString::default(),
                hits: vec![],
                at: None,
                _follows: follows,
            });
        }
        if let Some(finding) = self.finding() {
            let field = finding.field.clone();
            let all = 0..field.value(cx).len();
            field.select(all, w, cx);
            w.focus(&field.focus_handle(cx), cx);
        }
        cx.notify();
        true
    }

    /// The words are others now.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(finding) = self.finding() else {
            return;
        };
        let words = finding.field.value(cx);
        // The caret has only moved.
        if words == finding.words {
            return;
        }
        if let Some(finding) = self.finding_mut() {
            (finding.words, finding.at) = (words, None);
        }
        self.count_hits(cx);
    }

    /// The file reads differently now, or the words do. Whoever was at a place stays there. If it
    /// is gone, they are at the one that has its number now.
    fn count_hits(&mut self, cx: &mut Context<Self>) {
        let Some(finding) = self.finding() else {
            return;
        };
        let phrase = Phrase::new(&finding.words);
        let hits = phrase
            .map(|phrase| self.places(&phrase))
            .unwrap_or_default();
        if let Some(finding) = self.finding_mut() {
            let own = finding.at.and_then(|at| finding.hits.get(at));
            let same = own.and_then(|own| hits.iter().position(|hit| hit == own));
            finding.at = same.or(finding.at.filter(|at| *at < hits.len()));
            finding.hits = hits;
        }
        self.mark_hits();
        cx.notify();
    }

    fn go_on(&mut self, on: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = self.finding_mut() else {
            return;
        };
        finding.at = step(finding.at, finding.hits.len(), on);
        let hit = finding.at.and_then(|at| finding.hits.get(at)).cloned();
        self.mark_hits();
        if let Some(hit) = hit {
            self.reveal(&hit, w, cx);
        }
        cx.notify();
    }

    fn end_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        *self.finding_mut() = None;
        self.mark_hits();
        let next = self.after_find(cx);
        w.focus(&next, cx);
        cx.notify();
    }

    /// Whether a key was for the field. Ask it first.
    fn find_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        let shift = stroke.modifiers.shift;
        let only_shift = Modifiers {
            shift,
            ..Modifiers::default()
        };
        let in_field = self.finding().is_some_and(|finding| {
            let field = &finding.field;
            field.focus_handle(cx).is_focused(w) && !field.is_composing(cx)
        });
        if !in_field || stroke.modifiers != only_shift {
            return false;
        }
        match stroke.key.as_str() {
            "enter" => self.go_on(!shift, w, cx),
            "escape" if !shift => self.end_find(w, cx),
            _ => return false,
        }
        true
    }

    fn drawn_find(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let finding = self.finding()?;
        let colors = self.at().colors(cx);
        let count = finding.hits.len();
        let words = (!finding.words.trim().is_empty()).then(|| said(finding.at, count));
        let id = self.part("find-bar");
        let bar = div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(FIND)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(kit::space(56))
                    .child(finding.field.show_bare(colors, w, cx)),
            )
            .child(self.press(
                "find-before",
                "Previous place",
                count > 0,
                cx,
                |this, w, cx| {
                    this.go_on(false, w, cx);
                },
            ))
            .child(
                self.press("find-next", "Next place", count > 0, cx, |this, w, cx| {
                    this.go_on(true, w, cx);
                }),
            )
            .children(
                words.map(|words| kit::status(colors, self.part("found"), words, false).w_auto()),
            )
            .child(self.press("find-end", "Done", true, cx, |this, w, cx| {
                this.end_find(w, cx);
            }));
        // Of a large sheet in Google.
        let some = self.paper().part().filter(|part| {
            let all = Area::new(0..part.size.0, 0..part.size.1);
            !part.areas.iter().any(|own| own.holds(&all))
        });
        let some = some.map(|_| {
            let words = if self.can_show_all(cx) {
                format!("{SOME} {OTHERS}")
            } else {
                SOME.to_owned()
            };
            kit::note(colors, self.part("find-some"), words)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_1()
                .px_6()
                .py_2()
                .child(bar)
                .children(some),
        )
    }
}
