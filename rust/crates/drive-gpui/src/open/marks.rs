//! Marks in a PDF, on screen: highlighting what is selected, comments, and drawing. The pages
//! are those of `aulora-pdf-view`, and this lies over them. Where a mark is in the file,
//! `aulora_client_edit::marks` works out.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use aulora_api::{
    documents::{Annotation, Content, Mark, Page, Pdf as About, Point as Place, Rect},
    files::PageSource,
};
use aulora_client_edit::marks::{
    HIGHLIGHTS, Noted, PENS, Shade, Space, comment, highlight, ink, noted,
};
use aulora_pdf_view::{Leaf, PdfView, Selected, Selection};
use gpui::{
    BorderStyle, Bounds, CursorStyle, Hsla, MouseButton, MouseMoveEvent, PathBuilder, Pixels,
    Point, Rgba, canvas, fill, outline, point, size as sized,
};

use super::*;

/// How thick a line is that somebody draws, in points of the page.
const THICK: f32 = 2.;
/// The picture of a comment, in points of the window.
const NOTE: f32 = 14.;
const WHO: &str = "Whoever can open the file sees your marks once they are saved.";
const NEWER: &str = "Somebody has saved another version meanwhile. It is shown once you have saved your marks or \
                     dropped them.";
const FIRST: &str = "Save your marks first, or drop them.";
const STAYS: &str = "The file’s earlier versions keep what you remove.";
const HERE: &str = "Press where the comment belongs. Escape ends it.";
const DRAWS: &str = "Draw with the pointer held down. Escape ends it.";

/// What the pointer does on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tool {
    /// It selects text.
    #[default]
    Read,
    /// It says where a comment belongs.
    Point,
    Draw,
}

/// What was drawn of the pages last.
#[derive(Default)]
struct Drawn {
    /// Those that are in view: where each is in the window, and its scale.
    view: BTreeMap<u32, (Bounds<Pixels>, f32)>,
    /// In points, of every page that was in view.
    sizes: BTreeMap<u32, (f32, f32)>,
}

/// Somebody writes a comment for this place of a page.
struct Commenting {
    page: u32,
    at: (f32, f32),
    field: Field,
}

/// The marks of one version that aren't in it yet.
pub(super) struct Marking {
    /// The pages as the file has them, once they are here.
    about: Option<About>,
    drawn: Rc<RefCell<Drawn>>,
    tool: Tool,
    light: usize,
    pen: usize,
    added: Vec<Mark>,
    /// They are on their way to the server, and in none of the versions that are here.
    sent: Vec<Mark>,
    stroke: Option<(u32, Vec<(f32, f32)>)>,
    commenting: Option<Commenting>,
    /// The ID of the field for a comment.
    field: SharedString,
    /// The pointer has said where a comment belongs, and nobody writes yet.
    fresh: bool,
    /// Goes up with every change.
    changes: u64,
}

fn page_of(mark: &Mark) -> usize {
    match mark {
        Mark::Highlight { page, .. }
        | Mark::Ink { page, .. }
        | Mark::Comment { page, .. }
        | Mark::Remove { page, .. } => *page,
    }
}

/// Where a mark of the file is that is to be removed, if the file says.
fn removed_from(mark: &Mark, page: &Page) -> Option<Rect> {
    let Mark::Remove { name, .. } = mark else {
        return None;
    };
    let mut all = page.annotations.iter();
    all.find(|own| own.name.as_ref() == Some(name))?.rect
}

/// Somewhere on the mark, to find it again.
fn place_of(mark: &Mark, page: &Page) -> Option<Place> {
    match mark {
        Mark::Highlight { quads, .. } => quads.first().map(|quad| quad.top_left),
        Mark::Ink { strokes, .. } => strokes.first()?.first().copied(),
        Mark::Comment { at, .. } => Some(*at),
        Mark::Remove { .. } => removed_from(mark, page).map(|rect| Place {
            x: rect.left,
            y: rect.top,
        }),
    }
}

fn shade(color: [f64; 3], strong: f64) -> Hsla {
    let [r, g, b] = color.map(|part| part as f32);
    let a = strong as f32;
    Rgba { r, g, b, a }.into()
}

impl Marking {
    fn new(field: SharedString, sent: Vec<Mark>) -> Self {
        Self {
            about: None,
            drawn: Rc::default(),
            tool: Tool::Read,
            light: 0,
            pen: 0,
            added: vec![],
            sent,
            stroke: None,
            commenting: None,
            field,
            fresh: false,
            changes: 0,
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.changes += 1;
        cx.notify();
    }

    fn page(&self, page: u32) -> Option<&Page> {
        self.about.as_ref()?.pages.get(page as usize)
    }

    /// The size of a page as it is shown. One that nobody has seen has it only from the file,
    /// and then only if a unit there is a point.
    fn size(&self, page: u32) -> Option<(f32, f32)> {
        let seen = self.drawn.borrow().sizes.get(&page).copied();
        seen.or_else(|| {
            let own = self.page(page)?;
            let is_point = (own.user_unit - 1.).abs() < 1e-6;
            let size = (
                (own.crop.right - own.crop.left) as f32,
                (own.crop.top - own.crop.bottom) as f32,
            );
            let turned = !own.rotate.is_multiple_of(180);
            is_point.then_some(if turned { (size.1, size.0) } else { size })
        })
    }

    fn space(&self, page: u32) -> Option<Space> {
        Space::new(self.page(page)?, self.size(page)?)
    }

    /// Whether somebody has something here that is nowhere else.
    fn has_work(&self, cx: &App) -> bool {
        !self.added.is_empty() || self.stroke.is_some() || self.written(cx).is_some()
    }

    /// What somebody writes in the field for a comment.
    fn written(&self, cx: &App) -> Option<String> {
        let own = self.commenting.as_ref()?;
        let text = own.field.value(cx).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    /// All words that aren't on their way yet, for copying when they can't be saved any more.
    fn words(&self, cx: &App) -> Vec<String> {
        let own = self.added.iter().filter_map(|mark| match mark {
            Mark::Comment { text, .. } => Some(text.clone()),
            _ => None,
        });
        own.chain(self.written(cx)).collect()
    }

    /// Highlights what is selected, on every page that it is on.
    fn highlight(
        &mut self,
        selection: &Selection,
        names: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let color = HIGHLIGHTS[self.light];
        let mut new = vec![];
        for (part, name) in selection.parts.iter().zip(names) {
            let Some(space) = self.space(part.page) else {
                return Err(format!(
                    "Go to page {} first, so that its size is known.",
                    part.page + 1
                ));
            };
            let page = part.page as usize;
            new.extend(highlight(&space, page, &part.lines, color, name));
        }
        if new.is_empty() {
            return Err("There is no text there that can be highlighted.".into());
        }
        self.added.append(&mut new);
        self.changed(cx);
        Ok(())
    }

    fn begin_comment(&mut self, page: u32, at: (f32, f32), cx: &mut Context<Self>) {
        let field = Field::text(self.field.clone(), "Comment", 3, cx);
        // One that somebody has begun goes to the new place.
        let field = self.commenting.take().map_or(field, |own| own.field);
        self.commenting = Some(Commenting { page, at, field });
        self.tool = Tool::Read;
        self.changed(cx);
    }

    fn comment(&mut self, name: String, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(own) = &self.commenting else {
            return Ok(());
        };
        let space = self.space(own.page).ok_or("This page can’t be marked.")?;
        let text = own.field.value(cx);
        let mark = comment(&space, own.page as usize, own.at, &text, name)?;
        self.added.push(mark);
        self.commenting = None;
        self.changed(cx);
        Ok(())
    }

    /// Where on a page the pointer is, in points.
    fn at(&self, page: u32, at: Point<Pixels>) -> Option<(f32, f32)> {
        let (bounds, scale) = *self.drawn.borrow().view.get(&page)?;
        let own = at - bounds.origin;
        Some((own.x.as_f32() / scale, own.y.as_f32() / scale))
    }

    fn down(&mut self, page: u32, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(at) = self.at(page, at) else { return };
        match self.tool {
            Tool::Read => {}
            Tool::Point => {
                self.fresh = true;
                self.begin_comment(page, at, cx);
            }
            Tool::Draw => {
                self.stroke = Some((page, vec![at]));
                self.changed(cx);
            }
        }
    }

    fn pull(&mut self, page: u32, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.at(page, event.position);
        let Some((own, points)) = &mut self.stroke else {
            return;
        };
        // It can have been let go outside of the page.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.lift(cx);
        }
        if let Some(at) = at.filter(|_| *own == page) {
            points.push(at);
            self.changed(cx);
        }
    }

    /// The line is done. It gets its name when it is saved.
    fn lift(&mut self, cx: &mut Context<Self>) {
        let Some((page, points)) = self.stroke.take() else {
            return;
        };
        let space = self.space(page);
        let mark = space.and_then(|space| {
            let page = page as usize;
            ink(
                &space,
                page,
                &[points],
                THICK,
                PENS[self.pen],
                String::new(),
            )
        });
        self.added.extend(mark);
        self.changed(cx);
    }

    /// All that is added, each with a name of its own.
    fn named(&self, mut new: impl FnMut() -> Option<String>) -> Option<Vec<Mark>> {
        let named = self.added.iter().map(|mark| {
            let mut mark = mark.clone();
            if let Mark::Ink { name, .. } = &mut mark
                && name.is_empty()
            {
                *name = new()?;
            }
            Some(mark)
        });
        named.collect()
    }
}

/// Draws what is marked on a page, and takes the pointer while somebody draws or points.
fn over(own: &Entity<Marking>, leaf: &Leaf, cx: &App) -> AnyElement {
    let this = own.read(cx);
    let (page, scale) = (leaf.page, leaf.scale);
    let size = (leaf.width / scale, leaf.height / scale);
    let space = this.page(page).and_then(|page| Space::new(page, size));
    let marks = this.sent.iter().chain(&this.added);
    let marks: Vec<Mark> = marks
        .filter(|mark| page_of(mark) == page as usize)
        .cloned()
        .collect();
    let about = this.page(page);
    let going = marks.iter().filter_map(|mark| removed_from(mark, about?));
    let going: Vec<Rect> = going.collect();
    let stroke = this.stroke.as_ref().filter(|(at, _)| *at == page);
    let stroke = stroke.map(|(_, points)| (points.clone(), PENS[this.pen].color));
    let drawn = this.drawn.clone();
    let picture = canvas(
        move |bounds, _, _| {
            let mut drawn = drawn.borrow_mut();
            drawn.view.insert(page, (bounds, scale));
            drawn.sizes.insert(page, size);
        },
        move |bounds, (), w, _| {
            let at = |(x, y): (f32, f32)| {
                point(
                    bounds.origin.x + px(x * scale),
                    bounds.origin.y + px(y * scale),
                )
            };
            let line = |points: &[(f32, f32)], width: f32, color: Hsla, w: &mut Window| {
                let Some(first) = points.first() else { return };
                let wide = px((width * scale).max(1.));
                if points.len() == 1 {
                    let own = at(*first);
                    let origin = point(own.x - wide / 2., own.y - wide / 2.);
                    return w.paint_quad(fill(
                        Bounds {
                            origin,
                            size: sized(wide, wide),
                        },
                        color,
                    ));
                }
                let mut path = PathBuilder::stroke(wide);
                path.move_to(at(*first));
                for point in &points[1..] {
                    path.line_to(at(*point));
                }
                if let Ok(path) = path.build() {
                    w.paint_path(path, color);
                }
            };
            for mark in &marks {
                let Some(space) = &space else { break };
                match mark {
                    Mark::Highlight {
                        quads,
                        color,
                        opacity,
                        ..
                    } => {
                        for quad in quads {
                            let one = space.to_page(quad.top_left);
                            let other = space.to_page(quad.bottom_right);
                            let (from, to) = (at(one), at(other));
                            let area = Bounds {
                                origin: from,
                                size: sized(to.x - from.x, to.y - from.y),
                            };
                            w.paint_quad(fill(area, shade(*color, *opacity)));
                        }
                    }
                    Mark::Ink {
                        strokes,
                        width,
                        color,
                        ..
                    } => {
                        for stroke in strokes {
                            let points = stroke.iter().map(|at| space.to_page(*at));
                            let points: Vec<_> = points.collect();
                            line(&points, space.points(*width), shade(*color, 1.), w);
                        }
                    }
                    Mark::Comment {
                        at: place, color, ..
                    } => {
                        let middle = at(space.to_page(*place));
                        let half = px(NOTE / 2.);
                        let area = Bounds {
                            origin: point(middle.x - half, middle.y - half),
                            size: sized(px(NOTE), px(NOTE)),
                        };
                        w.paint_quad(fill(area, shade(*color, 1.)));
                        let edge = shade([0.; 3], 0.8);
                        w.paint_quad(outline(area, edge, BorderStyle::Solid));
                    }
                    // It is in the picture of the page until the next version is here.
                    Mark::Remove { .. } => {}
                }
            }
            for rect in &going {
                let Some(space) = &space else { break };
                let corner = |x, y| at(space.to_page(Place { x, y }));
                let one = corner(rect.left, rect.top);
                let other = corner(rect.right, rect.bottom);
                let from = point(one.x.min(other.x), one.y.min(other.y));
                let to = point(one.x.max(other.x), one.y.max(other.y));
                let area = Bounds {
                    origin: from,
                    size: sized(to.x - from.x, to.y - from.y),
                };
                w.paint_quad(fill(area, shade([1.; 3], 0.7)));
                let edge = shade(PENS[0].color, 1.);
                w.paint_quad(outline(area, edge, BorderStyle::Dashed));
            }
            if let Some((points, color)) = &stroke {
                line(points, THICK, shade(*color, 1.), w);
            }
        },
    )
    .size_full();
    let takes = this.tool != Tool::Read;
    let (down, moves, up) = (own.clone(), own.clone(), own.clone());
    div()
        .size_full()
        .when(takes, |x| {
            // Mouse only: nobody can draw by hand with keys. A comment has a button for its place.
            x.cursor(CursorStyle::Crosshair)
                .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                    down.update(cx, |this, cx| this.down(page, event.position, cx));
                })
                .on_mouse_move(move |event, _, cx| {
                    moves.update(cx, |this, cx| this.pull(page, event, cx));
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    up.update(cx, |this, cx| this.lift(cx));
                })
        })
        .child(picture)
        .into_any_element()
}

/// The pages of one version.
pub(super) struct Sheets {
    revision: i64,
    view: Entity<PdfView>,
    marks: Entity<Marking>,
    /// Whether the pointer selects text there.
    reads: bool,
    /// The place to go back to once the pages are here.
    back: Option<(u32, f32)>,
    /// Why nothing can be marked.
    problem: Option<String>,
    _follows: [Subscription; 3],
}

impl FileView {
    pub(super) fn pdf_focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.pdf.as_ref()?.view.focus_handle(cx))
    }

    pub(super) fn find_in_pdf(&self, w: &mut Window, cx: &mut App) -> bool {
        let Some(pdf) = &self.pdf else { return false };
        pdf.view.clone().update(cx, |view, cx| view.find(w, cx));
        true
    }

    /// Whether somebody has marks that aren't saved, and is told so before the rest changes.
    pub(super) fn has_marks(&mut self, cx: &mut Context<Self>) -> bool {
        let own = self
            .pdf
            .as_ref()
            .is_some_and(|pdf| pdf.marks.read(cx).has_work(cx));
        if own {
            self.said = Some((FIRST.into(), true));
            cx.notify();
        }
        own
    }

    /// Another number for other marks, and 0 for none.
    pub(super) fn marks_revision(&self, cx: &App) -> u64 {
        let Some(pdf) = &self.pdf else { return 0 };
        let marks = pdf.marks.read(cx);
        if !marks.has_work(cx) {
            return 0;
        }
        let typed = marks.written(cx).map_or(0, |text| text.len() as u64);
        marks.changes + typed + 1
    }

    /// The pages go, and with them what they say. Comments that nobody has received come back.
    pub(super) fn close_pdf(&mut self, cx: &App) -> Vec<String> {
        let pdf = self.pdf.take();
        pdf.map(|pdf| pdf.marks.read(cx).words(cx))
            .unwrap_or_default()
    }

    /// Shows the pages of the version that is wanted. Whoever has marks that aren't saved goes
    /// on with the one that they are on.
    pub(super) fn follow_pdf(&mut self, cx: &mut Context<Self>) {
        let wanted = self.sheet(cx).and_then(|sheet| {
            let (file, shown) = (sheet.file()?, sheet.shown()?);
            let is_pdf = shown.viewer == Viewer::Pages(Pdf::Server);
            is_pdf.then_some(self.looking.unwrap_or(file.revision))
        });
        let Some(revision) = wanted else { return };
        let same = self
            .pdf
            .as_ref()
            .is_some_and(|pdf| pdf.revision == revision || pdf.marks.read(cx).has_work(cx));
        if !same {
            self.open_pdf(revision, cx);
        }
        self.know_pages(cx);
    }

    fn open_pdf(&mut self, revision: i64, cx: &mut Context<Self>) {
        let access = self.files.read(cx).access().clone();
        let of = PageSource::File {
            file: self.id.clone(),
            revision,
        };
        let (host, name) = (self.host.clone(), self.name(cx));
        let id = format!("{}.{revision}", self.id);
        let view = cx.new(|cx| PdfView::new(host, access, of, id, name, cx));
        // What waits for a connection isn't in any version yet, also after a restart.
        let sheet = self.sheet(cx);
        let waits = sheet.filter(|sheet| sheet.stop().is_none() && self.looking.is_none());
        let sent = match waits.and_then(Sheet::unsaved) {
            Some(Edits::Pdf(all)) => all,
            _ => vec![],
        };
        let field = self.id("comment");
        let marks = cx.new(|_| Marking::new(field, sent));
        let own = marks.clone();
        view.update(cx, |view, cx| {
            view.set_over(move |leaf, cx| Some(over(&own, leaf, cx)), cx);
        });
        let follows = [
            cx.observe(&marks, |this, marks, cx| {
                let reads = marks.read(cx).tool == Tool::Read;
                // Only then, since it also drops what is selected.
                if let Some(pdf) = this.pdf.as_mut().filter(|pdf| pdf.reads != reads) {
                    pdf.reads = reads;
                    pdf.view.update(cx, |view, cx| view.set_selects(reads, cx));
                }
                if marks.update(cx, |marks, _| std::mem::take(&mut marks.fresh)) {
                    this.focus_comment(cx);
                }
                cx.notify();
            }),
            cx.observe(&view, |this, _, cx| {
                this.go_back(cx);
                cx.notify();
            }),
            cx.subscribe(&view, |_, _, _: &Selected, cx| cx.notify()),
        ];
        let had = self.pdf.take();
        // Their own marks are in the new version, and they go on where the last one is.
        let back = had.and_then(|pdf| {
            let marks = pdf.marks.read(cx);
            let last = marks.sent.last()?;
            let page = u32::try_from(page_of(last)).ok()?;
            let place = place_of(last, marks.page(page)?)?;
            let (_, top) = marks.space(page)?.to_page(place);
            Some((page, top))
        });
        self.next = Some(view.focus_handle(cx));
        self.pdf = Some(Sheets {
            revision,
            view,
            marks,
            reads: true,
            back,
            problem: None,
            _follows: follows,
        });
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.read_version(&id, revision, now));
    }

    /// Takes over how the pages lie in the file, which marks need.
    fn know_pages(&mut self, cx: &mut Context<Self>) {
        let Some(pdf) = &self.pdf else { return };
        let (revision, marks) = (pdf.revision, pdf.marks.clone());
        let Some(sheet) = self.sheet(cx) else { return };
        let problem = sheet.problem(revision).map(str::to_owned);
        let (there, all) = sheet.progress(revision);
        let about = match sheet.content_of(revision) {
            Some(Content::Pdf(about)) if all == Some(there) => Some(about),
            _ => None,
        };
        let new = about.filter(|_| marks.read(cx).about.is_none()).cloned();
        if let Some(pdf) = &mut self.pdf {
            pdf.problem = problem;
        }
        if let Some(about) = new {
            marks.update(cx, |marks, cx| {
                marks.about = Some(about);
                cx.notify();
            });
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(pdf) = &mut self.pdf else { return };
        let is_here = !pdf.marks.read(cx).drawn.borrow().view.is_empty();
        if let Some((page, top)) = pdf.back.filter(|_| is_here) {
            pdf.back = None;
            let view = pdf.view.clone();
            view.update(cx, |view, cx| view.reveal(page, top, cx));
        }
    }

    // What someone does.

    fn mark(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Marking, &mut Context<Marking>) -> Result<(), String>,
    ) {
        let Some(pdf) = &self.pdf else { return };
        self.said = None;
        if let Err(why) = pdf.marks.clone().update(cx, act) {
            self.said = Some((why.into(), true));
        }
        cx.notify();
    }

    fn new_name(&self, cx: &App) -> Option<String> {
        let drive = self.files.read(cx).drive(cx)?;
        drive.new_id().map(|id| id.to_string())
    }

    fn mark_selection(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.pdf.as_ref().map(|pdf| pdf.view.clone()) else {
            return;
        };
        let Some(selection) = view.read(cx).selection(cx) else {
            return;
        };
        let names = selection.parts.iter().filter_map(|_| self.new_name(cx));
        let names: Vec<String> = names.collect();
        self.mark(cx, |marks, cx| marks.highlight(&selection, names, cx));
        if self.said.is_none() {
            view.update(cx, |view, cx| view.clear_selection(cx));
        }
        self.next = Some(view.focus_handle(cx));
    }

    /// At what is selected, or else where the pointer says.
    fn comment(&mut self, cx: &mut Context<Self>) {
        let Some(pdf) = &self.pdf else { return };
        let selection = pdf.view.read(cx).selection(cx);
        let place = selection.and_then(|selection| {
            let part = selection.parts.first()?;
            let [left, top, ..] = *part.lines.first()?;
            Some((part.page, (left, top)))
        });
        match place {
            Some((page, at)) => self.comment_at(page, at, cx),
            None => self.mark(cx, |marks, cx| {
                marks.tool = Tool::Point;
                cx.notify();
                Ok(())
            }),
        }
    }

    fn comment_at(&mut self, page: u32, at: (f32, f32), cx: &mut Context<Self>) {
        self.mark(cx, |marks, cx| {
            marks.begin_comment(page, at, cx);
            Ok(())
        });
        self.focus_comment(cx);
    }

    fn focus_comment(&mut self, cx: &App) {
        let marks = self.pdf.as_ref().map(|pdf| pdf.marks.read(cx));
        let own = marks.and_then(|marks| marks.commenting.as_ref());
        if let Some(own) = own {
            self.next = Some(own.field.focus_handle(cx));
        }
    }

    fn add_comment(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.new_name(cx) else {
            return;
        };
        self.mark(cx, |marks, cx| marks.comment(name, cx));
        if self.said.is_none() {
            self.next = self.pdf_focus(cx);
        }
    }

    /// One version of all marks. If somebody else has saved meanwhile, the server puts them into
    /// the newer version, or says that they don't fit.
    fn save_marks(&mut self, cx: &mut Context<Self>) {
        let Some(pdf) = &self.pdf else { return };
        let (seen, marks) = (pdf.revision, pdf.marks.clone());
        if marks.read(cx).written(cx).is_some() {
            self.said = Some(("Add the comment first, or drop it.".into(), true));
            return cx.notify();
        }
        let Some(all) = marks.read(cx).named(|| self.new_name(cx)) else {
            return;
        };
        let (id, edits) = (self.id.clone(), Edits::Pdf(all.clone()));
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit_seen(&id, seen, edits, now))
        });
        let result = result.unwrap_or_else(|| Err(SIGNED_OUT.into()));
        self.mark(cx, |marks, cx| {
            // Nothing of it is lost if it couldn't be kept.
            result?;
            marks.sent.extend(all);
            (marks.added, marks.tool) = (vec![], Tool::Read);
            marks.changed(cx);
            Ok(())
        });
        self.next = self.pdf_focus(cx);
    }

    /// Whether Escape or Enter was for a mark.
    pub(super) fn marks_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pdf) = &self.pdf else { return false };
        let marks = pdf.marks.read(cx);
        let own = marks.commenting.as_ref();
        let field = own.map(|own| own.field.clone());
        let writes = field
            .is_some_and(|field| field.focus_handle(cx).is_focused(w) && !field.is_composing(cx));
        let tool = marks.tool;
        match event.keystroke.key.as_str() {
            "enter" if writes && !event.is_held => self.add_comment(cx),
            "escape" if writes => self.drop_comment(cx),
            "escape" if tool != Tool::Read => self.use_tool(Tool::Read, cx),
            _ => return false,
        }
        true
    }

    /// Takes a mark of the file off with the next save, or leaves it there after all.
    fn remove_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.mark(cx, |marks, cx| {
            match marks.added.iter().position(|own| *own == mark) {
                Some(at) => drop(marks.added.remove(at)),
                None => marks.added.push(mark),
            }
            marks.changed(cx);
            Ok(())
        });
        // A newer version can have waited for this.
        self.follow(cx);
    }

    fn drop_comment(&mut self, cx: &mut Context<Self>) {
        self.mark(cx, |marks, cx| {
            marks.commenting = None;
            marks.changed(cx);
            Ok(())
        });
        self.next = self.pdf_focus(cx);
    }

    fn use_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.mark(cx, |marks, cx| {
            marks.lift(cx);
            marks.tool = tool;
            cx.notify();
            Ok(())
        });
    }

    // What is drawn.

    pub(super) fn drawn_pdf(&self, sheet: &Sheet, w: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(pdf) = &self.pdf else {
            let words = kit::status(self.host.colors(cx), self.id("body"), "Loading…", false);
            return div().p_6().child(words).into_any_element();
        };
        let edits = sheet.shown().is_some_and(|shown| shown.edit) && self.looking.is_none();
        let bar = edits.then(|| self.marks_bar(pdf, sheet, w, cx));
        // In view are only the pages that this frame draws, which comes after this.
        pdf.marks.read(cx).drawn.borrow_mut().view.clear();
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(bar)
            .child(div().flex_1().min_h_0().child(pdf.view.clone()))
            .into_any_element()
    }

    /// One color of some. The one that is used stands out.
    fn shades(
        &self,
        name: &str,
        all: &[Shade],
        used: usize,
        cx: &Context<Self>,
        choose: fn(&mut Marking, usize),
    ) -> Vec<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let one = |(at, own): (usize, &Shade)| {
            let kind = if at == used { Kind::Main } else { Kind::Other };
            let dot = div()
                .size(kit::space(3))
                .rounded(kit::space(1))
                .bg(shade(own.color, 1.));
            kit::button(
                colors,
                self.id(&format!("{name}.{}", own.key)),
                own.words,
                kind,
                true,
            )
            .gap_2()
            .child(dot)
            .aria_selected(at == used)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mark(cx, |marks, cx| {
                    choose(marks, at);
                    cx.notify();
                    Ok(())
                });
            }))
        };
        all.iter().enumerate().map(one).collect()
    }

    fn marks_bar(&self, pdf: &Sheets, sheet: &Sheet, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let marks = pdf.marks.read(cx);
        let bar = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(kit::color(colors.border));
        if marks.about.is_none() {
            let words = match &pdf.problem {
                Some(why) => format!("Nothing can be marked here. {why}"),
                None => "Finding out whether this PDF can be marked…".into(),
            };
            let id = self.id("marks-why");
            return bar.child(kit::status(colors, id, words, false));
        }
        let selects = pdf.view.read(cx).has_selection(cx);
        let draws = marks.tool == Tool::Draw;
        let points = marks.tool == Tool::Point;
        let count = marks.added.len();
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let tools = row()
            .child(self.button("mark", "Highlight", selects, cx, Self::mark_selection))
            .child(self.button("comment-begin", "Comment", !points, cx, Self::comment))
            .child(self.button(
                "draw",
                if draws { "Stop drawing" } else { "Draw" },
                true,
                cx,
                move |this, cx| {
                    let tool = if draws { Tool::Read } else { Tool::Draw };
                    this.use_tool(tool, cx);
                },
            ))
            .when(count > 0, |x| {
                x.child(
                    self.button("mark-back", "Take back the last", true, cx, |this, cx| {
                        this.mark(cx, |marks, cx| {
                            marks.added.pop();
                            marks.changed(cx);
                            Ok(())
                        });
                    }),
                )
                .child(
                    self.button("marks-drop", "Drop my marks", true, cx, |this, cx| {
                        this.mark(cx, |marks, cx| {
                            marks.added.clear();
                            marks.changed(cx);
                            Ok(())
                        });
                        // A newer version can have waited for this.
                        this.follow(cx);
                    }),
                )
                .child(self.button(
                    "marks-save",
                    "Save marks",
                    true,
                    cx,
                    Self::save_marks,
                ))
            });
        let shades = if draws {
            self.shades("pen", &PENS, marks.pen, cx, |marks, at| marks.pen = at)
        } else {
            self.shades("light", &HIGHLIGHTS, marks.light, cx, |marks, at| {
                marks.light = at;
            })
        };
        let first = marks.drawn.borrow().view.keys().next().copied();
        let hint = match marks.tool {
            Tool::Read => None,
            Tool::Point => Some(HERE),
            Tool::Draw => Some(DRAWS),
        };
        // Without a pointer there is this place, and every one that a search finds.
        let top = first.filter(|_| points).map(|page| {
            let words = format!("At the top of page {}", page + 1);
            self.button("comment-top", words, true, cx, move |this, cx| {
                this.comment_at(page, (NOTE, NOTE), cx);
            })
        });
        let is_behind = sheet
            .file()
            .is_some_and(|file| file.revision != pdf.revision);
        let waits = match count {
            0 => None,
            1 => Some("One mark isn’t saved yet.".to_owned()),
            _ => Some(format!("{count} marks aren’t saved yet.")),
        };
        let removes = marks
            .added
            .iter()
            .any(|own| matches!(own, Mark::Remove { .. }));
        let adds = marks
            .added
            .iter()
            .any(|own| !matches!(own, Mark::Remove { .. }));
        let waits = waits.map(|words| {
            let more = [adds.then_some(WHO), removes.then_some(STAYS)];
            let all = std::iter::once(words.as_str()).chain(more.into_iter().flatten());
            all.collect::<Vec<_>>().join(" ")
        });
        let field = marks.commenting.as_ref().map(|own| {
            row()
                .w_full()
                .child(div().flex_1().child(own.field.show(colors, w, cx)))
                .child(self.button(
                    "comment-add",
                    "Add the comment",
                    true,
                    cx,
                    Self::add_comment,
                ))
                .child(self.button("comment-drop", "Drop it", true, cx, Self::drop_comment))
        });
        bar.child(tools)
            .child(row().children(shades))
            .children(hint.map(|words| kit::status(colors, self.id("marks-hint"), words, false)))
            .children(top.map(|top| row().child(top)))
            .children(field)
            .children(waits.map(|words| kit::status(colors, self.id("marks-left"), words, false)))
            .children(
                (is_behind && marks.has_work(cx))
                    .then(|| kit::status(colors, self.id("marks-newer"), NEWER, true)),
            )
    }

    /// Whether all marks are saved, or nothing if the file has none that can be drawn into its pages.
    pub(super) fn is_marked(&self, cx: &Context<Self>) -> Option<bool> {
        let marks = self.pdf.as_ref()?.marks.read(cx);
        let pages = marks.about.as_ref()?.pages.iter();
        let is_drawn = |own: &Annotation| {
            let stays = ["Text", "Link", "Popup", "Widget"].contains(&own.kind.as_str());
            // One with words of its own stays a mark, or nobody could read them in the copy.
            let shows = own.kind == "FreeText";
            let speaks = !shows
                && own
                    .text
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty());
            !own.hidden && !stays && !speaks
        };
        let has = pages.flat_map(|page| &page.annotations).any(is_drawn);
        has.then(|| !marks.has_work(cx) && marks.sent.is_empty())
    }

    /// Every mark and comment of the file, and the comments that aren't saved yet.
    pub(super) fn comments(&self, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let Some(pdf) = &self.pdf else { return vec![] };
        let marks = pdf.marks.read(cx);
        let Some(about) = &marks.about else {
            let id = self.id("comments-none");
            return vec![div().child(kit::status(colors, id, "Loading…", false))];
        };
        let pages = 0..u32::try_from(about.pages.len()).unwrap_or(u32::MAX);
        let sizes: Vec<_> = pages
            .map(|page| marks.size(page).unwrap_or_default())
            .collect();
        let own = marks.sent.iter().chain(&marks.added).filter_map(|mark| {
            let Mark::Comment { page, at, text, .. } = mark else {
                return None;
            };
            let space = u32::try_from(*page).ok().and_then(|page| marks.space(page));
            Some(Noted {
                page: *page,
                top: space.map(|space| space.to_page(*at).1),
                author: Some("You, not saved yet".into()),
                text: text.clone(),
                what: "Comment",
                remove: None,
            })
        });
        let all: Vec<Noted> = noted(about, &sizes).into_iter().chain(own).collect();
        if all.is_empty() {
            let words = "Nobody has marked anything on these pages.";
            return vec![div().child(kit::note(colors, self.id("comments-none"), words))];
        }
        let edits = self.looking.is_none()
            && self
                .sheet(cx)
                .and_then(Sheet::shown)
                .is_some_and(|shown| shown.edit);
        let row = |(at, own): (usize, Noted)| {
            let number = own.page + 1;
            let is_sent = own
                .remove
                .as_ref()
                .is_some_and(|it| marks.sent.contains(it));
            let goes = own
                .remove
                .as_ref()
                .is_some_and(|it| marks.added.contains(it));
            let remove = own.remove.filter(|_| edits && !is_sent).map(|mark| {
                let words = if goes { "Keep it" } else { "Remove" };
                self.button(
                    &format!("comment.{at}.remove"),
                    words,
                    true,
                    cx,
                    move |this, cx| this.remove_mark(mark.clone(), cx),
                )
                .aria_label(format!("{words}: {}, page {number}", own.what))
            });
            let state = if is_sent {
                Some("It is being removed.")
            } else {
                goes.then_some("It goes once you save your marks.")
            };
            let text = if own.text.is_empty() {
                own.what.to_owned()
            } else {
                own.text
            };
            let who = own.author.unwrap_or_else(|| "Somebody".into());
            let place = u32::try_from(own.page).ok().zip(own.top);
            let go = place.map(|(page, top)| {
                self.button(
                    &format!("comment.{at}"),
                    "Go there",
                    true,
                    cx,
                    move |this, cx| {
                        if let Some(pdf) = &this.pdf {
                            pdf.view.update(cx, |view, cx| view.reveal(page, top, cx));
                        }
                        this.next = this.pdf_focus(cx);
                        cx.notify();
                    },
                )
                .aria_label(format!("Go to this mark on page {number}"))
            });
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .child(kit::paragraph(self.id(&format!("comment.{at}.text")), text))
                .child(kit::note(
                    colors,
                    self.id(&format!("comment.{at}.who")),
                    format!("{who}, page {number}"),
                ))
                .children(state.map(|words| {
                    let id = self.id(&format!("comment.{at}.state"));
                    kit::status(colors, id, words, false)
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(go)
                        .children(remove),
                )
        };
        all.into_iter().enumerate().map(row).collect()
    }
}
