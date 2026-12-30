//! What someone sees of a PDF: its pages in one long column, and the buttons over it.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use aulora_api::files::PageSource;
use aulora_client_files::pages::{Column, MISSING};
use aulora_feature::Access;
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point,
    Render, Role, ScrollHandle, SharedString, Size, Stateful, Subscription, Task, Window, div, img,
    point, prelude::*, px,
};

use crate::{
    pages::{Answered, Pages, State, Words},
    select::{self, Area, Chosen, Cover, Known, Spot},
};

/// Between two pages, and around all of them.
const GAP: f32 = 16.;
const EDGE: f32 = 24.;
/// A page that fits isn't wider than this. Lines would be too long to read.
const MOST: f32 = 1_000.;
/// 1 fits into the window.
const ZOOMS: [f32; 8] = [0.5, 0.75, 1., 1.25, 1.5, 2., 3., 4.];
/// How far an arrow key goes.
const STEP: f32 = 60.;

/// So many pages are looked through before the window hears of it.
const BATCH: usize = 32;
/// A search ends with so many places. Nobody goes through more.
const PLACES: usize = 10_000;

const UNREADABLE: &str = "This page can’t be read.";
const UNLOADED: &str = "This page couldn’t be loaded.";
const UNREAD: &str = "The text of this page couldn’t be read, so it can’t be copied or searched.";
const CUT: &str = "Not all of the text on this page could be read, so some of it can be missing in what you copy.";
const EMPTY: &str = "This PDF has no pages.";
const FIND: &str = "Find in this PDF";

/// A page as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaf {
    pub page: u32,
    /// How large it is in the window, with `scale` already in it. Divided by that, both are
    /// the page's own size in points.
    pub width: f32,
    pub height: f32,
    /// Turns points of the page into those of the window.
    pub scale: f32,
}

/// What somebody has selected. Each page that something of it is on has a part.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub text: String,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub page: u32,
    /// One for each line, in points from the page's upper left corner.
    pub lines: Vec<Area>,
}

/// Something else is selected now, or nothing.
pub struct Selected;
impl EventEmitter<Selected> for PdfView {}

type Over = Rc<dyn Fn(&Leaf, &App) -> Option<AnyElement>>;

/// What somebody looks for. Each page is looked through once, beside the window's own thread.
/// Other words begin a new one, and with that the work for the old one ends.
#[derive(Default)]
struct Search {
    phrase: String,
    needle: Arc<[char]>,
    /// The places on each page that has any.
    hits: BTreeMap<usize, Vec<Range<usize>>>,
    count: usize,
    /// Pages that are looked through or wait for it, and those that wait.
    taken: BTreeSet<usize>,
    waits: VecDeque<usize>,
    /// So many are done, and of so many the server couldn't read all.
    done: usize,
    cut: usize,
    /// There were so many places that it ended before the last page.
    is_full: bool,
    /// The one that somebody is at: its page, and which it is there.
    at: Option<(usize, usize)>,
    is_running: bool,
    _work: Option<Task<()>>,
}

impl Search {
    fn take(&mut self, page: usize) {
        if !self.is_full && self.taken.insert(page) {
            self.waits.push_back(page);
        }
    }

    /// What was found on one page.
    fn add(&mut self, page: usize, hits: Vec<Range<usize>>, is_complete: bool) {
        self.done += 1;
        self.cut += usize::from(!is_complete);
        self.count += hits.len();
        if !hits.is_empty() {
            self.hits.insert(page, hits);
        }
        if self.count >= PLACES {
            self.is_full = true;
            self.waits.clear();
        }
    }

    /// Which of all places somebody is at, counted from zero.
    fn number(&self) -> Option<usize> {
        let (page, at) = self.at?;
        let before = self.hits.range(..page).map(|(_, hits)| hits.len());
        Some(before.sum::<usize>() + at)
    }

    /// The next place or the one before, from the page that somebody reads if they are at none.
    fn next(&self, on: bool, page: usize) -> Option<(usize, usize)> {
        let first = |(page, _): (&usize, &Vec<Range<usize>>)| (*page, 0);
        let last = |(page, hits): (&usize, &Vec<Range<usize>>)| (*page, hits.len() - 1);
        let (from, to) = match self.at {
            Some((page, at)) => {
                let here = self.hits.get(&page).map_or(0, Vec::len);
                if on && at + 1 < here {
                    return Some((page, at + 1));
                }
                if !on && at > 0 {
                    return Some((page, at - 1));
                }
                (page + 1, page)
            }
            None => (page, page + 1),
        };
        if on {
            let next = self.hits.range(from..).next();
            next.or_else(|| self.hits.first_key_value()).map(first)
        } else {
            let next = self.hits.range(..to).next_back();
            next.or_else(|| self.hits.last_key_value()).map(last)
        }
    }
}

/// How far a search is.
#[derive(Clone, Copy, Default)]
struct Progress {
    /// Pages that are done, with those that couldn't be read.
    done: usize,
    failed: usize,
    cut: usize,
    all: usize,
    is_full: bool,
}

/// One PDF. Drop it when access to its place ends.
pub struct PdfView {
    pages: Entity<Pages>,
    host: Host,
    /// For the IDs of what is in it.
    id: SharedString,
    name: SharedString,
    scroll: ScrollHandle,
    /// The room in the last frame.
    room: Size<Pixels>,
    zoom: f32,
    chosen: Option<Chosen>,
    /// The mouse is held down, and selects letters.
    pulls: bool,
    selects: bool,
    over: Option<Over>,
    field: Field,
    search: Search,
    /// A place to bring into view once its page has said where that is.
    shows: Option<Spot>,
    focus: FocusHandle,
    _follows: [Subscription; 3],
}

/// Where everything is, in the points of the window.
#[derive(Clone, Debug, PartialEq)]
struct Layout {
    /// Of a page, and of the whole column.
    width: f32,
    across: f32,
    down: f32,
    view: Range<usize>,
    /// Where the first page in view begins.
    start: f32,
}

fn layout(column: &Column, room: (f32, f32), top: f32, zoom: f32) -> Layout {
    let width = (room.0 - 2. * EDGE).clamp(80., MOST) * zoom;
    let seen = (top - EDGE, top - EDGE + room.1);
    let (view, start) = column.visible(seen, width, GAP);
    let count = column.len();
    let gap_after_the_last = if count > 0 { GAP } else { 0. };
    Layout {
        width,
        across: (width + 2. * EDGE).max(room.0),
        down: column.top(count, width, GAP) - gap_after_the_last + 2. * EDGE,
        view,
        start: start + EDGE,
    }
}

/// The page that somebody reads: the one at a third of the window, or the next one below that.
fn current(column: &Column, room: (f32, f32), top: f32, zoom: f32) -> usize {
    let width = layout(column, room, top, zoom).width;
    let line = top + room.1 / 3. - EDGE;
    let mut end = 0.;
    for page in 0..column.len() {
        end += column.height(page, width);
        if end >= line {
            return page;
        }
        end += GAP;
    }
    column.len().saturating_sub(1)
}

/// What is selected of a page, and where. Without the places of its letters it is all of it.
fn taken(chosen: Chosen, page: usize, words: &Words) -> (String, Vec<Area>) {
    match words {
        Words::Placed(text) => {
            let letters = chosen.on(page, text);
            (select::words(text, &letters), select::lines(text, letters))
        }
        Words::Bare { text, lines, .. } => (text.to_string(), lines.to_vec()),
    }
}

/// The next larger or smaller step.
fn zoomed(now: f32, larger: bool) -> f32 {
    let mut steps = ZOOMS.into_iter();
    if larger {
        steps.find(|step| *step > now).unwrap_or(now)
    } else {
        steps.rev().find(|step| *step < now).unwrap_or(now)
    }
}

/// What came of a search so far.
fn count_words(at: Option<usize>, hits: usize, progress: Progress) -> String {
    let Progress {
        done,
        failed,
        cut,
        all,
        is_full,
    } = progress;
    if is_full {
        let many = format!("more than {PLACES} places, and the rest wasn’t searched.");
        return match at {
            Some(at) => format!("{} of {many}", at + 1),
            None => format!("There are {many}"),
        };
    }
    let mut words = match (at, hits) {
        (_, 0) if done < all => String::new(),
        (_, 0) => "Nothing found.".into(),
        (Some(at), hits) => format!("{} of {hits}.", at + 1),
        (None, 1) => "1 place.".into(),
        (None, hits) => format!("{hits} places."),
    };
    let pages = |count: usize| if count == 1 { "page" } else { "pages" };
    if done < all {
        words += &format!(" Page {done} of {all} searched…");
    } else {
        if failed > 0 {
            words += &format!(" {failed} {} couldn’t be searched.", pages(failed));
        }
        if cut > 0 {
            words += &format!(" {cut} {} could be searched only in part.", pages(cut));
        }
    }
    words.trim().to_owned()
}

impl PdfView {
    pub fn new(
        host: Host,
        access: Access,
        of: PageSource,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pages = cx.new(|cx| Pages::new(access, of, cx));
        let id: SharedString = id.into();
        let field =
            Field::line(host.control_id(&format!("pdf.find.{id}")), FIND, cx).placeholder(FIND, cx);
        let follows = [
            cx.observe(&pages, |_, _, cx| cx.notify()),
            cx.subscribe(&pages, |this, _, answered: &Answered, cx| {
                this.answered(answered.0, cx);
            }),
            field.observe(cx, |this, cx| this.search(cx)),
        ];
        Self {
            pages,
            host,
            id,
            name: name.into(),
            scroll: ScrollHandle::new(),
            room: Size::default(),
            zoom: 1.,
            chosen: None,
            pulls: false,
            selects: true,
            over: None,
            field,
            search: Search::default(),
            shows: None,
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("pdf.{name}.{}", self.id))
    }

    fn space(&self) -> (f32, f32) {
        (self.room.width.as_f32(), self.room.height.as_f32())
    }

    fn top(&self) -> f32 {
        -self.scroll.offset().y.as_f32()
    }

    /// Goes so far down, or to an end.
    fn go(&self, top: f32, cx: &mut Context<Self>) {
        let pages = self.pages.read(cx);
        let Some(column) = pages.column() else { return };
        let all = layout(column, self.space(), 0., self.zoom).down;
        let most = (all - self.space().1).max(0.);
        let across = self.scroll.offset().x;
        self.scroll
            .set_offset(point(across, px(-top.clamp(0., most))));
        cx.notify();
    }

    fn page(&self, cx: &App) -> usize {
        let column = self.pages.read(cx).column();
        column.map_or(0, |column| {
            current(column, self.space(), self.top(), self.zoom)
        })
    }

    fn go_to(&self, page: usize, cx: &mut Context<Self>) {
        let width = |column: &Column| layout(column, self.space(), 0., self.zoom).width;
        let column = self.pages.read(cx).column();
        if let Some(top) = column.map(|column| column.top(page, width(column), GAP)) {
            self.go(top + EDGE / 2., cx);
        }
    }

    fn turn(&self, on: bool, cx: &mut Context<Self>) {
        let page = self.page(cx);
        let next = if on { page + 1 } else { page.saturating_sub(1) };
        self.go_to(next, cx);
    }

    /// Makes the pages larger or smaller around the place that somebody reads.
    fn zoom(&mut self, to: f32, cx: &mut Context<Self>) {
        let (space, top) = (self.space(), self.top());
        let column = self.pages.read(cx).column();
        let Some(column) = column.filter(|_| (to - self.zoom).abs() > f32::EPSILON) else {
            return;
        };
        let page = current(column, space, top, self.zoom);
        let place = |zoom: f32| {
            let width = layout(column, space, 0., zoom).width;
            let start = column.top(page, width, GAP) + EDGE;
            (start, column.height(page, width).max(1.))
        };
        let line = space.1 / 3.;
        let (old, new) = (place(self.zoom), place(to));
        let part = (top + line - old.0) / old.1;
        self.zoom = to;
        self.go(new.0 + part * new.1 - line, cx);
    }

    // What others do with it.

    /// Draws something over each page in view, exactly as large as the page.
    pub fn set_over(
        &mut self,
        over: impl Fn(&Leaf, &App) -> Option<AnyElement> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.over = Some(Rc::new(over));
        cx.notify();
    }

    /// False while somebody draws, so that the mouse belongs to what is over the page.
    pub fn set_selects(&mut self, selects: bool, cx: &mut Context<Self>) {
        self.selects = selects;
        self.clear_selection(cx);
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.pulls = false;
        self.choose(None, cx);
    }

    fn cover(&self, cx: &App) -> Cover {
        let pages = self.pages.read(cx);
        select::cover(self.chosen, |page| match pages.selected(page) {
            Some(words) => Known::Here(words.is_complete()),
            None if pages.is_unread(page) => Known::Failed,
            None => Known::Waits,
        })
    }

    /// Whether something is selected, and all of its pages are here.
    pub fn has_selection(&self, cx: &App) -> bool {
        self.cover(cx).is_whole()
    }

    /// Nothing before all pages of it are here: nobody would notice that something is missing.
    pub fn selection(&self, cx: &App) -> Option<Selection> {
        let chosen = self.chosen.filter(|_| self.has_selection(cx))?;
        let pages = self.pages.read(cx);
        let (mut texts, mut parts) = (vec![], vec![]);
        for page in chosen.pages() {
            let (text, lines) = taken(chosen, page, pages.selected(page)?);
            texts.push(text);
            if let (false, Ok(page)) = (lines.is_empty(), u32::try_from(page)) {
                parts.push(Part { page, lines });
            }
        }
        let text = texts.join("\n");
        (!text.trim().is_empty()).then_some(Selection { text, parts })
    }

    /// Brings this place of a page into view, a little below the edge. `top` is in points of
    /// the page.
    pub fn reveal(&mut self, page: u32, top: f32, cx: &mut Context<Self>) {
        let page = page as usize;
        let column = self.pages.read(cx).column();
        let found = column.and_then(|column| {
            let width = layout(column, self.space(), 0., self.zoom).width;
            let (wide, _) = column.size(page)?;
            Some(column.top(page, width, GAP) + EDGE + top * width / wide)
        });
        if let Some(down) = found {
            // Whoever sees it already stays where they are.
            let (seen, high) = (self.top(), self.space().1);
            if down < seen + EDGE || down > seen + high * 0.8 {
                self.go(down - high / 4., cx);
            }
        }
    }

    /// Gives the keyboard to the field for searching, as Mod+F does.
    pub fn find(&self, w: &mut Window, cx: &mut App) {
        w.focus(&self.field.focus_handle(cx), cx);
    }

    // Letters.

    fn choose(&mut self, chosen: Option<Chosen>, cx: &mut Context<Self>) {
        if self.chosen != chosen {
            self.chosen = chosen;
            self.shows = None;
            // Somebody can go far with Shift held down, over pages that they have never seen.
            let needed = chosen.map(Chosen::pages);
            self.pages.update(cx, |pages, cx| pages.need(needed, cx));
            cx.emit(Selected);
            cx.notify();
        }
    }

    /// Which page this place of the window is on, or is nearest to, and where on it in points.
    fn place(&self, at: Point<Pixels>, cx: &App) -> Option<(usize, (f32, f32))> {
        let column = self.pages.read(cx).column()?;
        let own = at - self.scroll.bounds().origin - self.scroll.offset();
        let now = layout(column, self.space(), self.top(), self.zoom);
        let down = own.y.as_f32() - EDGE;
        let mut start = 0.;
        let mut page = 0;
        while page + 1 < column.len() {
            let high = column.height(page, now.width);
            if down < start + high + GAP / 2. {
                break;
            }
            start += high + GAP;
            page += 1;
        }
        let points = column.size(page)?.0 / now.width;
        let across = own.x.as_f32() - (now.across - now.width) / 2.;
        Some((page, (across * points, (down - start) * points)))
    }

    fn press(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        w.prevent_default();
        if !self.selects {
            return;
        }
        let Some((page, place)) = self.place(event.position, cx) else {
            return;
        };
        let pages = self.pages.read(cx);
        let text = pages.text(page);
        let Some((text, at)) = text.and_then(|text| Some((text, select::nearest(text, place)?)))
        else {
            return self.choose(None, cx);
        };
        let spot = |at: usize| Spot { page, at };
        let chosen = match (event.click_count, self.chosen) {
            // Shift goes on from where it began.
            (1, Some(chosen)) if event.modifiers.shift => Some(Chosen {
                to: spot(at),
                ..chosen
            }),
            (2.., _) if select::is_on_text(text, place) => {
                let word = select::word(text, at);
                Some(Chosen {
                    from: spot(word.start),
                    to: spot(word.end),
                })
            }
            _ => Some(Chosen {
                from: spot(at),
                to: spot(at),
            }),
        };
        self.pulls = true;
        self.choose(chosen, cx);
    }

    fn pull(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        // It can have been let go outside of the window.
        self.pulls &= event.dragging();
        let Some(chosen) = self.chosen.filter(|_| self.pulls) else {
            return;
        };
        let (room, top) = (self.scroll.bounds(), self.top());
        if event.position.y > room.bottom() - px(EDGE) {
            self.go(top + STEP / 2., cx);
        } else if event.position.y < room.top() + px(EDGE) {
            self.go(top - STEP / 2., cx);
        }
        let Some((page, place)) = self.place(event.position, cx) else {
            return;
        };
        let text = self.pages.read(cx).text(page);
        if let Some(at) = text.and_then(|text| select::nearest(text, place)) {
            let to = Spot { page, at };
            self.choose(Some(Chosen { to, ..chosen }), cx);
        }
    }

    /// Makes the selection longer or shorter by a word, also over the end of a page.
    fn step(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(chosen) = self.chosen else { return };
        let pages = self.pages.read(cx);
        let Spot { page, at } = chosen.to;
        let Some(text) = pages.text(page) else { return };
        let next = select::step(text, at, on);
        let to = if next != at {
            Spot { page, at: next }
        } else if on && pages.text(page + 1).is_some() {
            Spot {
                page: page + 1,
                at: 0,
            }
        } else if let Some((page, text)) = page
            .checked_sub(1)
            .filter(|_| !on)
            .and_then(|page| Some((page, pages.text(page)?)))
        {
            Spot {
                page,
                at: text.boxes.len(),
            }
        } else {
            return;
        };
        self.choose(Some(Chosen { to, ..chosen }), cx);
        self.show_spot(to, cx);
    }

    /// A page has said what is on it, or can't.
    fn answered(&mut self, page: usize, cx: &mut Context<Self>) {
        if !self.search.phrase.is_empty() && self.pages.read(cx).words(page).is_some() {
            self.search.take(page);
            self.look_through(cx);
        }
        if let Some(spot) = self.shows.take_if(|spot| spot.page == page)
            && self.pages.read(cx).text(page).is_some()
        {
            self.show_spot(spot, cx);
        }
        if self.chosen.is_some_and(|own| own.pages().contains(&page)) {
            // Now it can be all of it.
            cx.emit(Selected);
        }
        cx.notify();
    }

    fn show_spot(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let Some(text) = self.pages.read(cx).text(spot.page) else {
            // Its page comes into view meanwhile, and is read by that.
            self.shows = Some(spot);
            return self.go_to(spot.page, cx);
        };
        let at = spot.at.min(text.boxes.len().saturating_sub(1));
        let areas = select::lines(text, at..at + 1);
        let top = areas.first().map(|area| area[1]);
        if let (Some(top), Ok(page)) = (top, u32::try_from(spot.page)) {
            self.reveal(page, top, cx);
        }
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if let Some(selection) = self.selection(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(selection.text));
        }
    }

    /// What is selected, or without that the page that somebody reads.
    fn copy_shown(&self, cx: &mut Context<Self>) {
        if self.cover(cx) != Cover::Nothing {
            return self.copy(cx);
        }
        let page = self.page(cx);
        let words = self.pages.read(cx).text(page).map(|text| text.text.clone());
        if let Some(words) = words.filter(|words| !words.trim().is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(words));
        }
    }

    /// All of the page that somebody reads.
    fn choose_page(&mut self, cx: &mut Context<Self>) {
        let page = self.page(cx);
        let count = self.pages.read(cx).text(page).map(|it| it.boxes.len());
        if let Some(count) = count {
            let (from, to) = (Spot { page, at: 0 }, Spot { page, at: count });
            self.choose(Some(Chosen { from, to }), cx);
        }
    }

    // Searching.

    fn search(&mut self, cx: &mut Context<Self>) {
        let phrase = self.field.value(cx).trim().to_owned();
        if phrase == self.search.phrase {
            return;
        }
        self.search = Search {
            needle: select::needle(&phrase),
            phrase,
            ..Search::default()
        };
        if self.search.phrase.is_empty() {
            self.pages.update(cx, |pages, _| pages.stop());
        } else {
            for page in self.pages.read(cx).known() {
                self.search.take(page);
            }
            self.pages.update(cx, Pages::read_all);
            self.look_through(cx);
        }
        cx.notify();
    }

    /// Looks through the pages that wait for it, unless that goes on already.
    fn look_through(&mut self, cx: &mut Context<Self>) {
        if self.search.is_running || self.search.waits.is_empty() {
            return;
        }
        self.search.is_running = true;
        let needle = Arc::clone(&self.search.needle);
        let executor = cx.background_executor().clone();
        self.search._work = Some(cx.spawn(async move |this, cx| {
            while let Ok(batch) = this.update(cx, |this, cx| this.batch(cx))
                && !batch.is_empty()
            {
                let needle = Arc::clone(&needle);
                let looks = executor.spawn(async move {
                    let look = |(page, words): (usize, Words)| {
                        let hits = select::find(words.as_str(), &needle);
                        (page, hits, words.is_complete())
                    };
                    batch.into_iter().map(look).collect::<Vec<_>>()
                });
                let found = looks.await;
                let _ = this.update(cx, |this, cx| {
                    for (page, hits, is_complete) in found {
                        this.search.add(page, hits, is_complete);
                    }
                    if this.search.is_full {
                        this.pages.update(cx, |pages, _| pages.stop());
                    }
                    cx.notify();
                });
            }
        }));
    }

    /// The next pages to look through. Without any it has ended.
    fn batch(&mut self, cx: &App) -> Vec<(usize, Words)> {
        let count = self.search.waits.len().min(BATCH);
        let pages = self.pages.read(cx);
        let next = self.search.waits.drain(..count);
        let next = next.filter_map(|page| Some((page, pages.words(page)?)));
        let batch: Vec<_> = next.collect();
        self.search.is_running = !batch.is_empty();
        batch
    }

    /// Goes to the next or the last hit, from the page that somebody reads. It is selected
    /// then, to copy it or to mark it.
    fn go_on(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some((page, at)) = self.search.next(on, self.page(cx)) else {
            return;
        };
        self.search.at = Some((page, at));
        let (from, to) = {
            let letters = &self.search.hits[&page][at];
            (letters.start, letters.end)
        };
        let from = Spot { page, at: from };
        let to = Spot { page, at: to };
        self.choose(Some(Chosen { from, to }), cx);
        self.show_spot(from, cx);
        cx.notify();
    }

    /// What came of the search, in words.
    fn said(&self, cx: &App) -> Option<String> {
        if self.search.phrase.is_empty() {
            return None;
        }
        let pages = self.pages.read(cx);
        let all = pages.column().map_or(0, Column::len);
        let (_, failed) = pages.read_so_far();
        let progress = Progress {
            done: self.search.done + failed,
            failed,
            cut: self.search.cut,
            all,
            is_full: self.search.is_full,
        };
        let at = self.search.number();
        Some(count_words(at, self.search.count, progress))
    }

    fn field_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        match stroke.key.as_str() {
            "enter" if !self.field.is_composing(cx) => self.go_on(!stroke.modifiers.shift, cx),
            "escape" if !self.search.phrase.is_empty() => {
                self.field.set_value("", cx);
                w.focus(&self.focus, cx);
            }
            // Everything else is for the field. [`Self::key`] leaves it alone.
            _ => return,
        }
        cx.stop_propagation();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        // Whoever types there moves no page.
        if self.field.focus_handle(cx).is_focused(w) {
            return;
        }
        if stroke.modifiers.secondary(cx) {
            match stroke.key.as_str() {
                "c" => self.copy(cx),
                "a" => self.choose_page(cx),
                _ => return,
            }
            return cx.stop_propagation();
        }
        // macOS reports the arrow keys with the function modifier, and `+` can need Shift.
        let modifiers = Modifiers {
            function: false,
            shift: false,
            ..stroke.modifiers
        };
        if modifiers != Modifiers::default() {
            return;
        }
        let (top, high) = (self.top(), self.space().1);
        // A line of the last screen stays in view.
        let screen = (high - STEP).max(STEP);
        match stroke.key.as_str() {
            // It presses a button that has the keyboard.
            "space" if !self.focus.is_focused(w) => return,
            "up" => self.go(top - STEP, cx),
            "down" => self.go(top + STEP, cx),
            "pageup" => self.go(top - screen, cx),
            "space" if stroke.modifiers.shift => self.go(top - screen, cx),
            "pagedown" | "space" => self.go(top + screen, cx),
            "home" => self.go(0., cx),
            "end" => self.go(f32::MAX, cx),
            "left" | "right" if stroke.modifiers.shift && self.chosen.is_some() => {
                self.step(stroke.key == "right", cx);
            }
            // Without a selection it closes what the PDF is in.
            "escape" if self.chosen.is_some_and(|chosen| !chosen.is_empty()) => {
                self.clear_selection(cx);
            }
            "left" => self.turn(false, cx),
            "right" => self.turn(true, cx),
            "+" | "=" => self.zoom(zoomed(self.zoom, true), cx),
            "-" => self.zoom(zoomed(self.zoom, false), cx),
            "0" => self.zoom(1., cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// After each frame: what is in view now, and as sharp as this screen can show it.
    fn look(&mut self, w: &Window, cx: &mut Context<Self>) {
        let room = self.scroll.bounds().size;
        if room != self.room {
            self.room = room;
            cx.notify();
        }
        let column = self.pages.read(cx).column();
        if room.width <= px(0.) {
            return;
        }
        let Some(at) = column.map(|column| layout(column, self.space(), self.top(), self.zoom))
        else {
            return;
        };
        let sharp = (at.width * w.scale_factor()).ceil() as u32;
        self.pages
            .update(cx, |pages, cx| pages.look(at.view, sharp, cx));
    }

    fn sheet(&self, page: usize, at: &Layout, top: f32, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let pages = self.pages.read(cx);
        let (count, high, readable) = pages.column().map_or((0, 0., false), |column| {
            let high = column.height(page, at.width);
            (column.len(), high, column.readable(page))
        });
        let sheet = pages.sheet(page);
        let picture = sheet.and_then(|sheet| sheet.picture());
        let problem = if !readable {
            Some(UNREADABLE)
        } else if sheet.is_some_and(|sheet| sheet.has_failed())
            || (pages.is_stuck() && picture.is_none())
        {
            Some(UNLOADED)
        } else {
            None
        };
        // Whoever can't see the picture gets what is on it, or why it isn't there.
        let says = match (problem, pages.text(page)) {
            (Some(problem), None) => problem,
            (_, Some(text)) => text.text.as_str(),
            (None, None) if pages.is_unread(page) => UNREAD,
            (None, None) => "Loading…",
        };
        let mut spoken = format!("Page {} of {count}. ", page + 1);
        if pages.text(page).is_some_and(|text| text.missing) {
            spoken += MISSING;
            spoken += " ";
        }
        spoken += says;
        div()
            .id(self.id(&format!("page.{page}")))
            .role(Role::Group)
            .aria_label(spoken)
            .absolute()
            .left(px((at.across - at.width) / 2.))
            .top(px(top))
            .w(px(at.width))
            .h(px(high))
            .bg(kit::color(colors.surface_2))
            .when(self.selects, |x| x.cursor_text())
            .child(match (picture, problem) {
                (Some(picture), _) => img(picture.clone())
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
                (None, problem) => {
                    let words = kit::text(problem.unwrap_or("Loading…"));
                    words.p_6().into_any_element()
                }
            })
            .children(self.marks(page, at.width, cx))
            .children(self.leaf(page, at.width, cx).and_then(|leaf| {
                let over = self.over.as_ref()?(&leaf, cx)?;
                Some(div().absolute().top_0().left_0().size_full().child(over))
            }))
    }

    fn leaf(&self, page: usize, width: f32, cx: &App) -> Option<Leaf> {
        let column = self.pages.read(cx).column()?;
        Some(Leaf {
            page: u32::try_from(page).ok()?,
            width,
            height: column.height(page, width),
            scale: width / column.size(page)?.0,
        })
    }

    /// What is found and selected on a page.
    fn marks(&self, page: usize, width: f32, cx: &App) -> Vec<Div> {
        let pages = self.pages.read(cx);
        let (Some(leaf), Some(text)) = (self.leaf(page, width, cx), pages.text(page)) else {
            return vec![];
        };
        let color = kit::color(self.host.colors(cx).accent);
        let mark = |[left, top, right, bottom]: Area, strong: f32| {
            div()
                .absolute()
                .left(px(left * leaf.scale))
                .top(px(top * leaf.scale))
                .w(px((right - left) * leaf.scale))
                .h(px((bottom - top) * leaf.scale))
                .bg(color.opacity(strong))
        };
        let hits = self.search.hits.get(&page).into_iter().flatten();
        let hits = hits.flat_map(|letters| select::lines(text, letters.clone()));
        let chosen = self.chosen.filter(|chosen| chosen.pages().contains(&page));
        let chosen = chosen.map(|chosen| select::lines(text, chosen.on(page, text)));
        let marks = hits.map(|area| mark(area, 0.2));
        let own = chosen.into_iter().flatten().map(|area| mark(area, 0.35));
        marks.chain(own).collect()
    }

    fn bar(&self, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let pages = self.pages.read(cx);
        let count = pages.column().map_or(0, Column::len);
        let page = self.page(cx);
        let text = pages.text(page);
        let cover = self.cover(cx);
        let has_chosen = cover != Cover::Nothing;
        // Never the page in place of a selection that isn't all here.
        let can_copy = match cover {
            Cover::Nothing => text.is_some_and(|text| !text.text.trim().is_empty()),
            cover => cover.is_whole(),
        };
        let missing = text.is_some_and(|text| text.missing);
        // What is selected says this by itself.
        let is_cut = !has_chosen && can_copy && text.is_some_and(|text| !text.complete);
        let can_read = pages.column().is_some_and(|column| column.readable(page));
        let is_unread = can_read && text.is_none() && pages.is_unread(page);
        let is_searched = !self.search.phrase.is_empty();
        let button = |id: &str, words: &'static str, enabled: bool| {
            kit::button(colors, self.id(id), words, Kind::Other, enabled)
        };
        let turn = |id: &str, words: &'static str, enabled: bool, on: bool| {
            button(id, words, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.turn(on, cx)))
            })
        };
        let size = |id: &str, words: &'static str, to: f32| {
            let enabled = (to - self.zoom).abs() > f32::EPSILON;
            button(id, words, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.zoom(to, cx)))
            })
        };
        let found = !self.search.hits.is_empty();
        let hit = |id: &str, words: &'static str, on: bool| {
            button(id, words, found).when(found, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.go_on(on, cx)))
            })
        };
        let place = format!("Page {} of {count}", page + 1);
        let failed = pages.is_stuck()
            || matches!(cover, Cover::Failed(_))
            || is_unread
            || (is_searched && pages.read_so_far().1 > 0)
            || pages.sheet(page).is_some_and(|sheet| sheet.has_failed());
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_6()
            .py_2()
            .child(turn("before", "Previous page", page > 0, false))
            .child(turn("next", "Next page", page + 1 < count, true))
            .child(kit::status(colors, self.id("place"), place, false).w_auto())
            .child(size("smaller", "Smaller", zoomed(self.zoom, false)))
            .child(size("larger", "Larger", zoomed(self.zoom, true)))
            .child(size("fit", "Fit", 1.))
            .child(
                div()
                    .w(px(220.))
                    .on_key_down(cx.listener(Self::field_key))
                    .child(self.field.show_bare(colors, w, cx)),
            )
            .child(hit("found.before", "Previous place", false))
            .child(hit("found.next", "Next place", true))
            .children(
                self.said(cx)
                    .map(|said| kit::status(colors, self.id("said"), said, false).w_auto()),
            )
            .child(
                button("copy", "Copy text", can_copy)
                    .aria_label(if has_chosen {
                        "Copy what is selected"
                    } else {
                        "Copy the text of this page"
                    })
                    .when(can_copy, |x| {
                        x.on_click(cx.listener(|this, _, _, cx| this.copy_shown(cx)))
                    }),
            )
            .children(cover.said().map(|(words, is_problem)| {
                kit::status(colors, self.id("cover"), words, is_problem)
            }))
            .when(is_cut, |x| {
                x.child(kit::status(colors, self.id("cut"), CUT, false))
            })
            .when(is_unread && !has_chosen, |x| {
                x.child(kit::status(colors, self.id("unread"), UNREAD, true))
            })
            .when(failed, |x| {
                x.child(button("again", "Try again", true).on_click(
                    cx.listener(|this, _, _, cx| this.pages.update(cx, Pages::try_again)),
                ))
            })
            .when(missing, |x| {
                x.child(kit::status(colors, self.id("missing"), MISSING, false))
            })
    }

    /// Why there are no pages, in their place.
    fn nothing(&self, words: SharedString, problem: bool, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let again = kit::button(colors, self.id("again"), "Try again", Kind::Other, true)
            .on_click(cx.listener(|this, _, _, cx| this.pages.update(cx, Pages::try_again)));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_3()
            .p_6()
            .child(kit::status(colors, self.id("status"), words, problem))
            .when(problem, |x| x.child(again))
            .into_any_element()
    }

    fn column(&self, cx: &Context<Self>) -> AnyElement {
        let pages = self.pages.read(cx);
        let column = match (pages.state(), pages.column()) {
            (State::Failed(why), _) => return self.nothing(why.clone().into(), true, cx),
            (_, Some(column)) if column.is_empty() => return self.nothing(EMPTY.into(), false, cx),
            (State::Here, Some(column)) => column,
            _ => return self.nothing("Loading…".into(), false, cx),
        };
        let at = layout(column, self.space(), self.top(), self.zoom);
        let mut top = at.start;
        // Nobody knows how much room there is before the first frame.
        let view = if self.room.width > px(0.) {
            at.view.clone()
        } else {
            0..0
        };
        let sheets = view.map(|page| {
            let sheet = self.sheet(page, &at, top, cx);
            top += column.height(page, at.width) + GAP;
            sheet
        });
        let sheets: Vec<_> = sheets.collect();
        div()
            .id(self.id("pages"))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            // Mouse only: the view takes the keyboard itself. A search selects what it finds.
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.pull(event, cx)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(at.across))
                    .h(px(at.down))
                    .children(sheets),
            )
            .into_any_element()
    }
}

impl Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PdfView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.on_next_frame(w, |this, w, cx| this.look(w, cx));
        let is_here = *self.pages.read(cx).state() == State::Here;
        let bar = is_here.then(|| self.bar(w, cx));
        div()
            .id(self.id("view"))
            .track_focus(&self.focus)
            .role(Role::Document)
            .aria_label(format!("PDF {}", self.name))
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .size_full()
            .children(bar)
            .child(self.column(cx))
    }
}

#[cfg(test)]
mod tests {
    use aulora_api::files::{PageText, Pages as Sizes};
    use aulora_feature::fixtures::id;

    use super::*;

    /// Three pages as wide as high.
    fn column() -> Column {
        let of = PageSource::Attachment {
            attachment: id("f1"),
        };
        let sizes = Sizes {
            sizes: vec![(10., 10.); 3],
            url: "/v2/p".into(),
        };
        Column::new(of, sizes, 0)
    }

    #[test]
    fn a_page_fits_into_the_window_and_the_column_has_edges() {
        let at = layout(&column(), (448., 300.), 0., 1.);
        assert_eq!((at.width, at.across), (400., 448.));
        assert_eq!(at.down, 3. * 400. + 2. * GAP + 2. * EDGE);
        assert_eq!((at.view, at.start), (0..1, EDGE));
        // Wide windows don't make lines that nobody can read.
        assert_eq!(layout(&column(), (4_000., 300.), 0., 1.).width, MOST);
        let large = layout(&column(), (448., 300.), 0., 2.);
        assert_eq!((large.width, large.across), (800., 848.));
    }

    #[test]
    fn the_page_that_somebody_reads_is_the_one_in_the_upper_part() {
        let at = |top: f32| current(&column(), (448., 300.), top, 1.);
        assert_eq!((at(0.), at(300.), at(400.)), (0, 0, 1));
        assert_eq!(at(980.), 2);
        // In the space between two pages it is the next one, and below all of them the last.
        assert_eq!((at(330.), at(5_000.)), (1, 2));
    }

    #[test]
    fn a_page_in_the_middle_is_taken_the_same_without_the_places_of_its_letters() {
        let place = |at: usize| [at as f32, if at < 6 { 0. } else { 12. }, at as f32 + 1., 0.];
        let mut boxes: Vec<Area> = (0..12).map(place).collect();
        boxes.iter_mut().for_each(|area| area[3] = area[1] + 10.);
        boxes[5] = [0.; 4];
        let text = PageText {
            text: "Tiles\nand oak".chars().take(12).collect(),
            boxes,
            complete: true,
            missing: false,
        };
        let chosen = Chosen {
            from: Spot { page: 0, at: 3 },
            to: Spot { page: 2, at: 1 },
        };
        let bare = taken(chosen, 1, &Words::bare(&text));
        assert_eq!((bare.0.as_str(), bare.1.len()), ("Tiles\nand oa", 2));
        assert_eq!(bare, taken(chosen, 1, &Words::Placed(Arc::new(text))));
    }

    #[test]
    fn a_search_says_how_far_it_is() {
        let words = count_words;
        let done = |done: usize| Progress {
            done,
            all: 9,
            ..Progress::default()
        };
        assert_eq!(words(None, 0, done(3)), "Page 3 of 9 searched…");
        assert_eq!(words(None, 1, done(9)), "1 place.");
        assert_eq!(words(Some(1), 4, done(9)), "2 of 4.");
        let left =
            "Nothing found. 2 pages couldn’t be searched. 1 page could be searched only in part.";
        let some = Progress {
            failed: 2,
            cut: 1,
            ..done(9)
        };
        assert_eq!(words(None, 0, some), left);
        let full = Progress {
            is_full: true,
            ..done(3)
        };
        assert_eq!(
            words(Some(4), PLACES, full),
            "5 of more than 10000 places, and the rest wasn’t searched."
        );
    }

    #[test]
    fn a_long_report_is_looked_through_once_and_its_places_stay_in_order() {
        const PAGES: usize = 1_000;
        let mut search = Search::default();
        // The pages come as the server answers, and some of them twice.
        let come: Vec<usize> = (0..PAGES).map(|at| at ^ 1).collect();
        let mut looked = 0;
        for page in come.iter().chain(&come) {
            search.take(*page);
            while let Some(page) = search.waits.pop_front() {
                looked += 1;
                let hits = if page % 100 == 0 {
                    vec![3..5, 8..9]
                } else {
                    vec![]
                };
                search.add(page, hits, true);
            }
        }
        assert_eq!((looked, search.done), (PAGES, PAGES));
        assert_eq!((search.count, search.number()), (20, None));
        // From the page that somebody reads, on and back, and round at both ends.
        assert_eq!(search.next(true, 150), Some((200, 0)));
        assert_eq!(search.next(false, 150), Some((100, 1)));
        assert_eq!(search.next(false, 100), Some((100, 1)));
        search.at = Some((100, 1));
        assert_eq!(search.number(), Some(3));
        assert_eq!(search.next(true, 0), Some((200, 0)));
        assert_eq!(search.next(false, 0), Some((100, 0)));
        search.at = Some((900, 1));
        assert_eq!(search.next(true, 0), Some((0, 0)));
        search.at = Some((0, 0));
        assert_eq!(search.next(false, 0), Some((900, 1)));
    }

    #[test]
    fn a_search_for_one_letter_ends_at_some_point() {
        let mut search = Search::default();
        search.take(0);
        search.take(1);
        search.add(0, vec![0..1; PLACES], true);
        assert!(search.is_full && search.waits.is_empty());
        search.take(2);
        assert!(search.waits.is_empty());
    }

    #[test]
    fn sizes_go_step_by_step_and_end() {
        assert_eq!((zoomed(1., true), zoomed(1., false)), (1.25, 0.75));
        assert_eq!((zoomed(4., true), zoomed(0.5, false)), (4., 0.5));
    }
}
