//! What is known of one PDF: how large its pages are, the pictures of those in view, and what
//! they say. It draws nothing.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::{Range, RangeInclusive},
    sync::Arc,
};

use aulora_api::{
    Failure,
    files::{Action, GetPageText, GetPages, PageSource, PageText, Pages as Sizes},
};
use aulora_api_client::sign_in::Request;
use aulora_client_files::pages::{Column, MOST_BYTES, Picture, ask};
use aulora_feature::Access;
use aulora_local_files::picture;
use gpui::{App, Context, EventEmitter, RenderImage, Subscription, Task};

use crate::select::{Area, lines};

/// Older graphics cards take no longer side than that.
const LONGEST: u32 = 8_192;
/// So many questions about texts are on their way at once while somebody searches. The server
/// opens the file for each.
const AT_ONCE: usize = 3;
/// So many pages before and after those in view keep their pictures.
const NEAR: usize = 3;
/// The places of so many letters stay here, which are 16 bytes each. Beyond that only the words and
/// the lines stay of pages that nobody sees. A search needs no more, nor does a selection that has all
/// of such a page, and the places can be asked for again.
const LETTERS: usize = if cfg!(test) { 40 } else { 1_000_000 };
const GONE: &str = "You aren’t signed in here any more.";
const TOO_OLD: &str = "This version of Aulora can’t read the server’s answer. Update it.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Asking,
    Here,
    /// The server has no pages for this one, or didn't answer. Why is in words.
    Failed(String),
}

/// The picture of one page.
#[derive(Default)]
pub struct Sheet {
    /// How wide it was asked for, in pixels, and the picture.
    shown: Option<(u32, Arc<RenderImage>)>,
    /// The width that is on its way. The older picture stays until then.
    asked: Option<u32>,
    failed: bool,
    _load: Option<Task<()>>,
}

impl Sheet {
    pub fn picture(&self) -> Option<&Arc<RenderImage>> {
        self.shown.as_ref().map(|(_, picture)| picture)
    }

    pub fn has_failed(&self) -> bool {
        self.failed && self.shown.is_none()
    }
}

/// The server has said what is on this page, or that it can't.
pub struct Answered(pub usize);
impl EventEmitter<Answered> for Pages {}

/// What a page says, for a search and for a selection.
#[derive(Clone)]
pub enum Words {
    Placed(Arc<PageText>),
    /// Without the places of the letters.
    Bare {
        text: Arc<str>,
        /// Of the whole page, as `lines` has them.
        lines: Arc<[Area]>,
        complete: bool,
    },
}

impl Words {
    pub fn bare(text: &PageText) -> Self {
        Self::Bare {
            text: text.text.as_str().into(),
            lines: lines(text, 0..text.boxes.len()).into(),
            complete: text.complete,
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Placed(text) => &text.text,
            Self::Bare { text, .. } => text,
        }
    }

    pub fn is_complete(&self) -> bool {
        match self {
            Self::Placed(text) => text.complete,
            Self::Bare { complete, .. } => *complete,
        }
    }
}

/// What is known of the text of one page.
#[derive(Default)]
struct Said {
    words: Option<Words>,
    has_failed: bool,
}

impl Said {
    fn placed(&self) -> Option<&PageText> {
        match &self.words {
            Some(Words::Placed(text)) => Some(text),
            _ => None,
        }
    }
}

pub struct Pages {
    access: Access,
    of: PageSource,
    state: State,
    column: Option<Column>,
    sheets: BTreeMap<u32, Sheet>,
    texts: BTreeMap<u32, Said>,
    /// Pages whose text is on its way.
    reading: BTreeSet<u32>,
    /// Those whose letters have their places here, and how many letters that are.
    placed: BTreeSet<u32>,
    letters: usize,
    /// Pages that have said something, and those that have only failed.
    known: usize,
    unread: usize,
    /// Somebody searches, so the text of every page is needed. All before `next` are asked for.
    reads_all: bool,
    next: u32,
    /// Somebody has selected these. The letters of the first and the last one stay, and `waits` has
    /// those that are missing.
    needed: Option<RangeInclusive<usize>>,
    waits: VecDeque<u32>,
    /// Pages around those that somebody sees.
    near: Range<usize>,
    /// Pages whose picture was refused once. The address may have ended, so it is asked for
    /// again, and the next time counts.
    refused: BTreeSet<u32>,
    /// No new address came. Nobody asks again by itself until the connection is back.
    stuck: bool,
    /// The server is asked for an address. Whatever the old one is good for has to wait.
    asking: bool,
    was_online: bool,
    asks: Option<Task<()>>,
    _watches: Subscription,
}

/// What the server answers to a request for reading. Asking twice does no harm.
fn read<A: Action>(answer: Result<String, Failure>) -> Result<A::Output, String> {
    let answer = answer.map_err(|failure| failure.message)?;
    serde_json::from_str(&answer).map_err(|_| TOO_OLD.to_owned())
}

/// Takes pictures from the graphics card too, where every window has its own.
fn drop_pictures(sheets: impl IntoIterator<Item = Sheet>, cx: &mut App) {
    let pictures = sheets.into_iter().filter_map(|sheet| sheet.shown);
    let pictures: Vec<_> = pictures.map(|(_, picture)| picture).collect();
    if !pictures.is_empty() {
        // A window can be drawing them right now.
        cx.defer(move |cx| {
            for picture in pictures {
                cx.drop_image(picture, None);
            }
        });
    }
}

impl Pages {
    pub fn new(access: Access, of: PageSource, cx: &mut Context<Self>) -> Self {
        let watches = access.watch(cx, Self::look_around);
        cx.on_release(|this, cx| drop_pictures(std::mem::take(&mut this.sheets).into_values(), cx))
            .detach();
        let mut this = Self {
            was_online: access.is_online(cx),
            access,
            state: State::Asking,
            column: None,
            sheets: BTreeMap::new(),
            texts: BTreeMap::new(),
            reading: BTreeSet::new(),
            placed: BTreeSet::new(),
            letters: 0,
            known: 0,
            unread: 0,
            reads_all: false,
            next: 0,
            needed: None,
            waits: VecDeque::new(),
            near: 0..0,
            refused: BTreeSet::new(),
            stuck: false,
            asking: false,
            asks: None,
            _watches: watches,
            of,
        };
        this.ask(&ask(this.of.clone()), cx);
        this
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Where each page is. Nothing until the server has answered.
    pub fn column(&self) -> Option<&Column> {
        self.column.as_ref()
    }

    pub fn sheet(&self, page: usize) -> Option<&Sheet> {
        self.sheets.get(&u32::try_from(page).ok()?)
    }

    fn said(&self, page: usize) -> Option<&Said> {
        self.texts.get(&u32::try_from(page).ok()?)
    }

    /// What is on a page, with the place of every letter.
    pub fn text(&self, page: usize) -> Option<&PageText> {
        self.said(page)?.placed()
    }

    pub fn words(&self, page: usize) -> Option<Words> {
        self.said(page)?.words.clone()
    }

    /// Whether the text of this page was asked for and didn't come.
    pub fn is_unread(&self, page: usize) -> bool {
        self.said(page).is_some_and(|said| said.has_failed)
    }

    /// The pages that have said something, in their order.
    pub fn known(&self) -> Vec<usize> {
        let known = self.texts.iter().filter(|(_, said)| said.words.is_some());
        known.map(|(page, _)| *page as usize).collect()
    }

    /// Reads what every page says, a few at a time.
    pub fn read_all(&mut self, cx: &mut Context<Self>) {
        self.reads_all = true;
        self.read_on(cx);
    }

    /// Nobody searches any more. What is on its way still arrives.
    pub fn stop(&mut self) {
        self.reads_all = false;
    }

    /// How many pages could be read, and how many couldn't.
    pub fn read_so_far(&self) -> (usize, usize) {
        (self.known, self.unread)
    }

    /// What is here of a page between the first and the last one that somebody has selected, or of
    /// those two. Nothing if that isn't enough: only a part of those two is selected, so each letter
    /// needs its place there.
    pub fn selected(&self, page: usize) -> Option<&Words> {
        let words = self.said(page)?.words.as_ref()?;
        let is_enough = matches!(words, Words::Placed(_)) || !self.is_end(page);
        is_enough.then_some(words)
    }

    /// Whether the selection begins or ends on this page.
    fn is_end(&self, page: usize) -> bool {
        let needed = self.needed.as_ref();
        needed.is_some_and(|own| *own.start() == page || *own.end() == page)
    }

    /// Reads these pages before all others, and keeps what a selection of them needs.
    pub fn need(&mut self, pages: Option<RangeInclusive<usize>>, cx: &mut Context<Self>) {
        if self.needed == pages {
            return;
        }
        self.needed = pages;
        self.wait_for_needed();
        self.read_on(cx);
    }

    fn wait_for_needed(&mut self) {
        let pages = self.needed.clone().into_iter().flatten();
        let missing = pages.filter(|page| self.selected(*page).is_none());
        self.waits = missing
            .filter_map(|page| u32::try_from(page).ok())
            .collect();
    }

    fn read_on(&mut self, cx: &mut Context<Self>) {
        let count = self.column.as_ref().map_or(0, Column::len);
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        while self.reading.len() < AT_ONCE {
            if let Some(page) = self.waits.pop_front() {
                if page < count {
                    self.read_page(page, cx);
                }
            } else if self.reads_all && self.next < count {
                let page = self.next;
                self.next += 1;
                // The words are enough here.
                let said = self.texts.get(&page);
                if said.is_none_or(|said| said.words.is_none()) {
                    self.read_page(page, cx);
                }
            } else {
                return;
            }
        }
    }

    /// Drops the places of the letters far away from what somebody sees, if there are too many. A
    /// selection can go over thousands of pages.
    fn make_room(&mut self) {
        while self.letters > LETTERS {
            let is_kept = |page: &u32| {
                let page = *page as usize;
                self.near.contains(&page) || self.is_end(page)
            };
            let far = |page: &u32| (*page as usize).abs_diff(self.near.start);
            // The farthest is the first or the last of those that can go.
            let mut all = self.placed.iter().filter(|page| !is_kept(page));
            let ends = [all.next(), all.next_back()];
            let ends = ends.into_iter().flatten();
            let Some(page) = ends.max_by_key(|page| far(page)).copied() else {
                return;
            };
            self.placed.remove(&page);
            let Some(said) = self.texts.get_mut(&page) else {
                continue;
            };
            if let Some(Words::Placed(text)) = &said.words {
                self.letters -= text.boxes.len();
                said.words = Some(Words::bare(text));
            }
        }
    }

    /// Whether nothing more is loaded until [`Self::try_again`].
    pub fn is_stuck(&self) -> bool {
        self.stuck
    }

    /// After a failure, when somebody asks for it or the connection is back.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        self.stuck = false;
        self.refused.clear();
        for sheet in self.sheets.values_mut() {
            sheet.failed = false;
        }
        // What a page says can have been refused too.
        for said in self.texts.values_mut() {
            said.has_failed = false;
        }
        (self.unread, self.next) = (0, 0);
        self.wait_for_needed();
        self.read_on(cx);
        if matches!(self.state, State::Failed(_)) {
            self.state = State::Asking;
            self.ask(&ask(self.of.clone()), cx);
        }
        cx.notify();
    }

    fn look_around(&mut self, cx: &mut Context<Self>) {
        if self.access.workspace(cx).is_none() {
            // Nothing of it may stay on screen.
            if self.state != State::Failed(GONE.into()) {
                drop_pictures(std::mem::take(&mut self.sheets).into_values(), cx);
                self.texts.clear();
                self.reading.clear();
                self.placed.clear();
                self.waits.clear();
                (self.letters, self.known, self.unread) = (0, 0, 0);
                (self.next, self.needed) = (0, None);
                (self.column, self.asks) = (None, None);
                self.state = State::Failed(GONE.into());
                cx.notify();
            }
            return;
        }
        let is_online = self.access.is_online(cx);
        let is_back = is_online && !self.was_online;
        self.was_online = is_online;
        let waits = self.stuck
            || self.sheets.values().any(|sheet| sheet.failed)
            || self.texts.values().any(|said| said.has_failed);
        if is_back && (waits || matches!(self.state, State::Failed(_))) {
            self.try_again(cx);
        }
    }

    /// The addresses of pictures end after a time that this computer measures itself.
    fn ticks(&self, cx: &App) -> i64 {
        i64::try_from(self.access.now(cx).ticks).unwrap_or(i64::MAX)
    }

    fn ask(&mut self, question: &GetPages, cx: &mut Context<Self>) {
        self.asking = true;
        let request = Request::post(GetPages::PATH, question);
        let answer = self.access.call(request, cx);
        self.asks = Some(cx.spawn(async move |this, cx| {
            let answer = read::<GetPages>(answer.await);
            let _ = this.update(cx, |this, cx| this.answered(answer, cx));
        }));
    }

    fn answered(&mut self, answer: Result<Sizes, String>, cx: &mut Context<Self>) {
        self.asking = false;
        let now = self.ticks(cx);
        match (&mut self.column, answer) {
            (Some(column), answer) => {
                self.stuck = answer.is_err();
                column.renewed(answer.ok(), now);
            }
            (None, Ok(sizes)) => {
                self.column = Some(Column::new(self.of.clone(), sizes, now));
                self.state = State::Here;
            }
            (None, Err(why)) => self.state = State::Failed(why),
        }
        cx.notify();
    }

    /// Someone sees these pages, so many pixels wide. Loads what is missing of them, and
    /// forgets the pictures of those far away.
    pub fn look(&mut self, view: Range<usize>, width: u32, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let now = self.ticks(cx);
        let Some(column) = &mut self.column else {
            return;
        };
        let wanted = column.pictures(view.clone(), width, now);
        let can_read = view.clone().any(|page| column.readable(page));
        if wanted.is_empty() && can_read && !self.stuck {
            if let Some(question) = column.renew(false, now) {
                self.ask(&question, cx);
            }
            return;
        }
        self.near = view.start.saturating_sub(NEAR)..view.end + NEAR;
        let is_far = |page: &u32| !self.near.contains(&(*page as usize));
        let far: Vec<u32> = self.sheets.keys().copied().filter(is_far).collect();
        let far: Vec<Sheet> = far
            .iter()
            .filter_map(|page| self.sheets.remove(page))
            .collect();
        drop_pictures(far, cx);
        for one in wanted {
            self.load(one, cx);
        }
        for page in view {
            if let Ok(page) = u32::try_from(page) {
                self.read_page(page, cx);
            }
        }
    }

    fn load(&mut self, one: Picture, cx: &mut Context<Self>) {
        let Picture { page, width, path } = one;
        let sheet = self.sheets.entry(page).or_default();
        let has = sheet.shown.as_ref().is_some_and(|(wide, _)| *wide >= width);
        if has || sheet.failed || sheet.asked.is_some_and(|asked| asked >= width) {
            return;
        }
        sheet.asked = Some(width);
        let fetched = self.access.fetch(&path, Some(0..MOST_BYTES), cx);
        let executor = cx.background_executor().clone();
        sheet._load = Some(cx.spawn(async move |this, cx| {
            let drawn = match fetched.await {
                // The end is missing if exactly so many came.
                Ok(bytes) if (bytes.0.len() as u64) < MOST_BYTES => {
                    let draws = executor.spawn(async move { picture::drawn(&bytes.0, LONGEST) });
                    draws.await.ok_or(false)
                }
                Ok(_) => Err(false),
                Err(_) => Err(true),
            };
            let _ = this.update(cx, |this, cx| this.loaded(page, width, drawn, cx));
        }));
    }

    /// The error says whether the server refused it.
    fn loaded(
        &mut self,
        page: u32,
        width: u32,
        drawn: Result<Arc<RenderImage>, bool>,
        cx: &mut Context<Self>,
    ) {
        let now = self.ticks(cx);
        let Some(sheet) = self.sheets.get_mut(&page) else {
            return;
        };
        sheet.asked = None;
        let old = match drawn {
            Ok(picture) => sheet.shown.replace((width, picture)),
            Err(true) if self.refused.insert(page) => {
                let column = self.column.as_mut();
                if let Some(question) = column.and_then(|column| column.renew(true, now)) {
                    self.ask(&question, cx);
                }
                None
            }
            Err(_) => {
                sheet.failed = true;
                None
            }
        };
        let old = old.map(|shown| Sheet {
            shown: Some(shown),
            ..Sheet::default()
        });
        drop_pictures(old, cx);
        cx.notify();
    }

    /// Asks for the letters of a page and their places, unless they are here or on their way, or
    /// that has failed.
    fn read_page(&mut self, page: u32, cx: &mut Context<Self>) {
        let said = self.texts.get(&page);
        let is_done = said.is_some_and(|said| said.has_failed || said.placed().is_some());
        if is_done || self.reading.contains(&page) {
            return;
        }
        let Some(column) = &self.column else { return };
        self.reading.insert(page);
        let request = Request::post(GetPageText::PATH, &column.text(page));
        let answer = self.access.call(request, cx);
        cx.spawn(async move |this, cx| {
            // Without it the page is still there to see.
            let text = read::<GetPageText>(answer.await).ok();
            let _ = this.update(cx, |this, cx| {
                this.reading.remove(&page);
                if this.column.is_some() {
                    this.took(page, text);
                    this.make_room();
                    cx.emit(Answered(page as usize));
                    this.read_on(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn took(&mut self, page: u32, text: Option<PageText>) {
        let said = self.texts.entry(page).or_default();
        let is_new = said.words.is_none();
        let Some(text) = text else {
            // Its words can be here from before.
            self.unread += usize::from(is_new);
            said.has_failed = true;
            return;
        };
        self.known += usize::from(is_new);
        if self.placed.insert(page) {
            self.letters += text.boxes.len();
            said.words = Some(Words::Placed(Arc::new(text)));
        }
    }
}

#[cfg(test)]
mod tests {
    use aulora_api::Code;
    use aulora_feature::{
        account,
        fixtures::{Played, SERVER, id, refusal},
    };
    use gpui::{AppContext as _, Entity, TestAppContext};
    use serde_json::{Value, json};

    use super::*;

    struct Stage {
        server: Entity<Played>,
        pages: Entity<Pages>,
    }

    fn sizes(url: &str) -> Value {
        json!({"sizes": [[100.0, 100.0], [100.0, 200.0], [0.0, 0.0], [100.0, 100.0],
            [100.0, 100.0], [100.0, 100.0], [100.0, 100.0], [100.0, 100.0]], "url": url})
    }

    fn png() -> Vec<u8> {
        let mut bytes = vec![];
        let to = &mut std::io::Cursor::new(&mut bytes);
        let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 8, 7, 255]));
        picture.write_to(to, image::ImageFormat::Png).unwrap();
        bytes
    }

    impl Stage {
        fn new(cx: &mut TestAppContext) -> Self {
            let server = cx.update(Played::start);
            cx.run_until_parked();
            let access = cx.update(|cx| account(SERVER, cx).unwrap());
            let of = PageSource::Attachment {
                attachment: id("f1"),
            };
            let pages = cx.new(|cx| Pages::new(access, of, cx));
            cx.run_until_parked();
            Self { server, pages }
        }

        fn play(
            &self,
            cx: &mut TestAppContext,
            act: impl FnOnce(&mut Played, &mut Context<Played>),
        ) {
            self.server.update(cx, act);
            cx.run_until_parked();
        }

        fn look(&self, view: Range<usize>, cx: &mut TestAppContext) {
            self.pages.update(cx, |pages, cx| pages.look(view, 100, cx));
            cx.run_until_parked();
        }

        /// The addresses that wait for bytes, without what is the same in all.
        fn wanted(&self, cx: &mut TestAppContext) -> Vec<String> {
            self.server.read_with(cx, |server, _| {
                let paths = server.fetches.iter().map(|(_, path, _)| path.clone());
                paths.collect()
            })
        }

        fn state(&self, cx: &mut TestAppContext) -> State {
            self.pages.read_with(cx, |pages, _| pages.state().clone())
        }

        fn has(&self, page: usize, cx: &mut TestAppContext) -> bool {
            self.pages.read_with(cx, |pages, _| {
                let sheet = pages.sheet(page);
                sheet.is_some_and(|sheet| sheet.picture().is_some())
            })
        }
    }

    #[gpui::test]
    fn pages_in_view_are_loaded_and_those_far_away_forgotten(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        assert_eq!(stage.state(cx), State::Here);
        stage.look(0..1, cx);
        assert_eq!(stage.wanted(cx), ["/v2/p/0/160", "/v2/p/1/160"]);
        // Asking again while they are on their way changes nothing.
        stage.look(0..1, cx);
        assert_eq!(stage.wanted(cx).len(), 2);
        stage.play(cx, |server, cx| server.give_part(&png(), cx));
        stage.play(cx, |server, cx| server.give_part(&png(), cx));
        assert!(stage.has(0, cx) && stage.has(1, cx));
        let text = json!({"text": "Tiles", "boxes": [], "complete": true, "missing": true});
        stage.play(cx, |server, cx| server.answer("files/page-text", &text, cx));
        let says = stage
            .pages
            .read_with(cx, |pages, _| pages.text(0).unwrap().text.clone());
        assert_eq!(says, "Tiles");
        // The third page can't be read, and has no picture.
        stage.look(7..8, cx);
        assert_eq!(stage.wanted(cx), ["/v2/p/7/160", "/v2/p/6/160"]);
        assert!(!stage.has(0, cx));
    }

    #[gpui::test]
    fn a_search_reads_all_pages_a_few_at_a_time(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.pages.update(cx, Pages::read_all);
        cx.run_until_parked();
        let asked = |stage: &Stage, cx: &mut TestAppContext| {
            stage.server.read_with(cx, |server, _| {
                let texts = server.asked.iter();
                texts
                    .filter(|(_, path)| path.ends_with("page-text"))
                    .count()
            })
        };
        assert_eq!(asked(&stage, cx), AT_ONCE);
        let text = json!({"text": "Tiles", "boxes": [], "complete": true, "missing": false});
        for _ in 0..7 {
            stage.play(cx, |server, cx| server.answer("files/page-text", &text, cx));
        }
        assert_eq!(asked(&stage, cx), 1);
        stage.play(cx, |server, cx| {
            server.refuse("files/page-text", &refusal(Code::Unavailable, "Busy."), cx);
        });
        let so_far =
            |cx: &mut TestAppContext| stage.pages.read_with(cx, |pages, _| pages.read_so_far());
        assert_eq!(so_far(cx), (7, 1));
        stage.pages.update(cx, Pages::try_again);
        cx.run_until_parked();
        assert_eq!((asked(&stage, cx), so_far(cx)), (1, (7, 0)));
    }

    /// How many questions about texts are open.
    fn open(stage: &Stage, cx: &mut TestAppContext) -> usize {
        stage.server.read_with(cx, |server, _| {
            let paths = server.asked.iter().map(|(_, path)| path);
            paths.filter(|path| path.ends_with("page-text")).count()
        })
    }

    /// Ten letters on each page, so four pages fill what a test has room for.
    fn ten() -> Value {
        json!({"text": "Tiles, old", "boxes": vec![[1., 1., 2., 2.]; 10], "complete": true})
    }

    fn answer(stage: &Stage, count: usize, cx: &mut TestAppContext) {
        for _ in 0..count {
            stage.play(cx, |server, cx| {
                server.answer("files/page-text", &ten(), cx);
            });
        }
    }

    #[gpui::test]
    fn nothing_more_is_read_once_nobody_searches(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.pages.update(cx, Pages::read_all);
        cx.run_until_parked();
        stage.pages.update(cx, |pages, _| pages.stop());
        answer(&stage, AT_ONCE, cx);
        assert_eq!(open(&stage, cx), 0);
        // The next search goes on where this one was.
        stage.pages.update(cx, Pages::read_all);
        cx.run_until_parked();
        assert_eq!(open(&stage, cx), AT_ONCE);
        answer(&stage, 5, cx);
        let known = stage.pages.read_with(cx, |pages, _| pages.known());
        assert_eq!((open(&stage, cx), known.len()), (0, 8));
    }

    #[gpui::test]
    fn far_pages_keep_their_words_and_lose_the_places_of_the_letters(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.look(0..1, cx);
        stage.pages.update(cx, Pages::read_all);
        cx.run_until_parked();
        answer(&stage, 8, cx);
        let placed = |cx: &mut TestAppContext| {
            stage.pages.read_with(cx, |pages, _| {
                let all = (0..8).filter(|page| pages.text(*page).is_some());
                all.collect::<Vec<_>>()
            })
        };
        assert_eq!(placed(cx), [0, 1, 2, 3]);
        stage.pages.read_with(cx, |pages, _| {
            assert_eq!(pages.words(7).unwrap().as_str(), "Tiles, old");
            assert_eq!(pages.read_so_far(), (8, 0));
        });
        // Whoever selects them gets back the one that only a part is selected of.
        let need = |pages: &mut Pages, cx: &mut Context<Pages>| pages.need(Some(2..=7), cx);
        stage.pages.update(cx, need);
        cx.run_until_parked();
        assert_eq!(open(&stage, cx), 1);
        answer(&stage, 1, cx);
        assert_eq!(placed(cx), [0, 1, 2, 3, 7]);
        assert_eq!(open(&stage, cx), 0);
        // They count once.
        let so_far = stage.pages.read_with(cx, |pages, _| pages.read_so_far());
        assert_eq!(so_far, (8, 0));
    }

    /// Somebody selects on the first page, goes to the last, and clicks there with Shift.
    #[gpui::test]
    fn a_long_selection_keeps_the_letters_of_its_ends_alone(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.look(7..8, cx);
        let need = |pages: &mut Pages, cx: &mut Context<Pages>| pages.need(Some(0..=7), cx);
        stage.pages.update(cx, need);
        cx.run_until_parked();
        answer(&stage, 8, cx);
        assert_eq!(open(&stage, cx), 0);
        stage.pages.read_with(cx, |pages, _| {
            let placed = (0..8).filter(|page| pages.text(*page).is_some());
            assert_eq!(placed.collect::<Vec<_>>(), [0, 4, 5, 6, 7]);
            // Nothing is missing all the same.
            assert!((0..8).all(|page| pages.selected(page).is_some()));
            let Some(Words::Bare { text, lines, .. }) = pages.selected(2) else {
                panic!("it has the place of each letter");
            };
            assert_eq!(
                (&**text, &lines[..]),
                ("Tiles, old", &[[1., 1., 2., 2.]][..])
            );
        });
        // Once it ends on such a page, a part of that is selected, and its letters come back.
        let need = |pages: &mut Pages, cx: &mut Context<Pages>| pages.need(Some(0..=2), cx);
        stage.pages.update(cx, need);
        cx.run_until_parked();
        let is_here = |pages: &Pages, _: &App| pages.selected(2).is_some();
        assert!(!stage.pages.read_with(cx, is_here));
        answer(&stage, 1, cx);
        assert!(stage.pages.read_with(cx, is_here));
    }

    #[gpui::test]
    fn a_text_that_was_refused_is_asked_for_again_once_the_connection_is_back(
        cx: &mut TestAppContext,
    ) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.look(5..6, cx);
        stage.play(cx, |server, cx| {
            server.refuse("files/page-text", &refusal(Code::Unavailable, "Busy."), cx);
        });
        let is_unread =
            |cx: &mut TestAppContext| stage.pages.read_with(cx, |pages, _| pages.is_unread(5));
        // It isn't asked for with every frame.
        stage.look(5..6, cx);
        assert_eq!((is_unread(cx), open(&stage, cx)), (true, 0));
        stage.play(cx, Played::cut);
        stage.play(cx, Played::reconnect);
        assert!(!is_unread(cx));
        stage.look(5..6, cx);
        assert_eq!(open(&stage, cx), 1);
        answer(&stage, 1, cx);
        let has_text = |pages: &Pages, _: &App| pages.text(5).is_some();
        assert!(stage.pages.read_with(cx, has_text));
    }

    #[gpui::test]
    fn an_address_that_has_ended_is_asked_for_once(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/old"), cx)
        });
        stage.look(5..6, cx);
        let count = stage.wanted(cx).len();
        for _ in 0..count {
            stage.play(cx, Played::refuse_part);
        }
        assert!(
            stage
                .server
                .read_with(cx, |server, _| server.is_asked("files/pages"))
        );
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/new"), cx)
        });
        stage.look(5..6, cx);
        assert_eq!(stage.wanted(cx)[0], "/v2/new/5/160");
        // Refused again, so it isn't the address.
        for _ in 0..stage.wanted(cx).len() {
            stage.play(cx, Played::refuse_part);
        }
        stage.look(5..6, cx);
        assert!(stage.wanted(cx).is_empty());
        let failed = |stage: &Stage, cx: &mut TestAppContext| {
            stage
                .pages
                .read_with(cx, |pages, _| pages.sheet(5).is_some_and(Sheet::has_failed))
        };
        assert!(failed(&stage, cx));
        stage.pages.update(cx, Pages::try_again);
        stage.look(5..6, cx);
        assert_eq!(stage.wanted(cx)[0], "/v2/new/5/160");
    }

    #[gpui::test]
    fn a_refusal_says_why_and_signing_out_leaves_nothing(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        let why = "This PDF is too large to be shown here. Save it to open it.";
        stage.play(cx, |server, cx| {
            server.refuse("files/pages", &refusal(Code::Invalid, why), cx);
        });
        assert_eq!(stage.state(cx), State::Failed(why.into()));
        stage.pages.update(cx, Pages::try_again);
        cx.run_until_parked();
        stage.play(cx, |server, cx| {
            server.answer("files/pages", &sizes("/v2/p"), cx)
        });
        stage.look(0..1, cx);
        stage.play(cx, |server, cx| server.give_part(&png(), cx));
        assert!(stage.has(0, cx));
        stage.play(cx, Played::sign_out);
        assert_eq!(stage.state(cx), State::Failed(GONE.into()));
        assert!(!stage.has(0, cx));
        assert!(
            stage
                .pages
                .read_with(cx, |pages, _| pages.column().is_none())
        );
    }
}
