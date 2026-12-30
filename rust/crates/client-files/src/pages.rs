//! The pages of a PDF that the server draws: where each is in a long column, which are in
//! view, and which pictures to load for that.
use aulora_api::files::{GetPageText, GetPages, MOST_WIDE, PageSource, PageText, Pages};
use std::ops::Range;

/// An address is given up this long after it came. The server's own ends a little later.
const FRESH_MS: i64 = 4 * 60 * 1000;
/// Pictures are asked for in these widths, so that a window that is made a little wider
/// doesn't load everything again.
const WIDTHS: [u32; 7] = [160, 320, 640, 960, 1280, 1600, MOST_WIDE];
/// What stands for a page that can't be read, in points: a sheet of A4.
const BLANK: (f32, f32) = (595.0, 842.0);

/// Say this beside a page if [`PageText::missing`](aulora_api::files::PageText::missing). Only
/// the text says so and not the picture, so ask for the [`text`](Column::text) of every page
/// that is shown.
pub const MISSING: &str = "Some characters on this page can't be shown.";

/// One PDF: a version of a file, or what a message or a card carries.
#[derive(Clone, Debug)]
pub struct Column {
    of: PageSource,
    pages: Pages,
    since: i64,
    asked: bool,
}

/// Ask for this many bytes of a picture at most, as the range `0..MOST_BYTES`. Hardly one is
/// larger. If exactly so many come, treat it as one that didn't load, since its end is missing.
pub const MOST_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub page: u32,
    /// In pixels.
    pub width: u32,
    /// On this server. It needs no session.
    pub path: String,
}

/// What a page says, for an app that only shows or reads out the words. The places take several times
/// as much room, and somebody can go through thousands of pages.
pub fn without_places(text: PageText) -> PageText {
    PageText {
        boxes: Vec::new(),
        ..text
    }
}

/// The first question about a PDF.
pub fn ask(of: PageSource) -> GetPages {
    GetPages { of }
}

impl Column {
    pub fn new(of: PageSource, pages: Pages, now: i64) -> Self {
        Self {
            of,
            pages,
            since: now,
            asked: false,
        }
    }

    pub fn len(&self) -> usize {
        self.pages.sizes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.sizes.is_empty()
    }

    /// Width and height in points. Nothing for a page that can't be read.
    pub fn size(&self, page: usize) -> Option<(f32, f32)> {
        self.pages
            .sizes
            .get(page)
            .copied()
            .filter(|_| self.readable(page))
    }

    /// False for a page that the server couldn't read. Say so in its place.
    pub fn readable(&self, page: usize) -> bool {
        let size = self.pages.sizes.get(page);
        size.is_some_and(|(width, height)| *width > 0.0 && *height > 0.0)
    }

    /// Height for each unit of width.
    fn shape(&self, page: usize) -> f32 {
        let size = self.pages.sizes.get(page).copied();
        let (width, height) = size.filter(|_| self.readable(page)).unwrap_or(BLANK);
        height / width
    }

    /// How high a page is that is so wide, in the same unit.
    pub fn height(&self, page: usize, width: f32) -> f32 {
        self.shape(page) * width
    }

    /// The pages of which something is between `top` and `bottom`, if all are `width` wide
    /// and `gap` apart, and how far down the first of them begins.
    pub fn visible(&self, (top, bottom): (f32, f32), width: f32, gap: f32) -> (Range<usize>, f32) {
        let (mut from, mut at) = (None, 0.0);
        let mut to = 0;
        for page in 0..self.len() {
            let end = at + self.height(page, width);
            if end >= top && at <= bottom {
                from.get_or_insert((page, at));
                to = page + 1;
            }
            at = end + gap;
            if at > bottom {
                break;
            }
        }
        let (from, start) = from.unwrap_or((0, 0.0));
        (from..to.max(from), start)
    }

    /// How far down a page begins.
    pub fn top(&self, page: usize, width: f32, gap: f32) -> f32 {
        let before = 0..page.min(self.len());
        before.map(|page| self.height(page, width) + gap).sum()
    }

    /// The pictures for these pages, and one more at either end. `width` is in pixels of the
    /// screen. Those in view come first. Empty while there is no address that works.
    ///
    /// They can be larger than the previews of attachments. `Accounts::fetch` of
    /// `aulora-account` takes only 1 MiB without a range, so give it `Some(0..MOST_BYTES)`.
    pub fn pictures(&self, view: Range<usize>, width: u32, now: i64) -> Vec<Picture> {
        if self.stale(now) {
            return Vec::new();
        }
        let wide = WIDTHS.into_iter().find(|wide| *wide >= width);
        let width = wide.unwrap_or(MOST_WIDE);
        let ends = [Some(view.end), view.start.checked_sub(1)];
        let near = ends.into_iter().flatten();
        let all = view.clone().chain(near).filter(|page| self.readable(*page));
        let pictures = all.filter_map(|page| {
            let page = u32::try_from(page).ok()?;
            Some(Picture {
                page,
                width,
                path: format!("{}/{page}/{width}", self.pages.url),
            })
        });
        pictures.collect()
    }

    fn stale(&self, now: i64) -> bool {
        now >= self.since + FRESH_MS
    }

    /// Asks for a new address, once, if the old one has ended or `refused` a picture.
    pub fn renew(&mut self, refused: bool, now: i64) -> Option<GetPages> {
        if self.asked || !(refused || self.stale(now)) {
            return None;
        }
        self.asked = true;
        Some(ask(self.of.clone()))
    }

    /// The answer to [`renew`](Self::renew), or `None` if there was none.
    pub fn renewed(&mut self, pages: Option<Pages>, now: i64) {
        self.asked = false;
        if let Some(pages) = pages {
            (self.pages, self.since) = (pages, now);
        }
    }

    /// Asks what a page says, to select, search and read aloud.
    pub fn text(&self, page: u32) -> GetPageText {
        GetPageText {
            of: self.of.clone(),
            page,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;

    fn source() -> PageSource {
        PageSource::Attachment {
            attachment: Id::new("a").unwrap(),
        }
    }

    fn column(sizes: &[(f32, f32)]) -> Column {
        let pages = Pages {
            sizes: sizes.to_vec(),
            url: "/v2/files/content/t".into(),
        };
        Column::new(source(), pages, 0)
    }

    #[test]
    fn the_words_of_a_page_stay_without_their_places() {
        let text = PageText {
            text: "Tiles".into(),
            boxes: vec![[1.0, 1.0, 2.0, 2.0]; 5],
            complete: false,
            missing: true,
        };
        let own = without_places(text.clone());
        assert_eq!(own.boxes.capacity(), 0);
        assert_eq!(
            (own.text, own.complete, own.missing),
            (text.text, false, true)
        );
    }

    #[test]
    fn pages_stand_below_each_other() {
        // 100, 200 and 50 high if they are 100 wide.
        let column = column(&[(10.0, 10.0), (10.0, 20.0), (20.0, 10.0)]);
        let at = |top, bottom| column.visible((top, bottom), 100.0, 10.0);
        assert_eq!(at(0.0, 50.0), (0..1, 0.0));
        assert_eq!(at(90.0, 115.0), (0..2, 0.0));
        assert_eq!(at(105.0, 200.0), (1..2, 110.0));
        assert_eq!(at(300.0, 9000.0), (1..3, 110.0));
        assert_eq!(at(315.0, 330.0), (2..3, 320.0));
        assert!(at(9000.0, 9100.0).0.is_empty());
        assert_eq!(column.top(2, 100.0, 10.0), 320.0);
    }

    #[test]
    fn pictures_come_in_a_few_widths_and_those_in_view_first() {
        let column = column(&[(10.0, 10.0), (10.0, 10.0), (0.0, 0.0), (10.0, 10.0)]);
        let of = |view, width| {
            let pictures = column.pictures(view, width, 0);
            let each = pictures.iter().map(|it| (it.page, it.width));
            each.collect::<Vec<_>>()
        };
        assert_eq!(of(1..2, 700), [(1, 960), (0, 960)]);
        assert_eq!(of(0..4, 9000), [(0, 2048), (1, 2048), (3, 2048)]);
        let first = &column.pictures(0..1, 1, 0)[0];
        assert_eq!(first.path, "/v2/files/content/t/0/160");
        // One that can't be read has a place all the same.
        assert_eq!((column.size(0), column.size(2)), (Some((10.0, 10.0)), None));
        assert!(!column.readable(2) && (column.height(2, 595.0) - 842.0).abs() < 0.1);
    }

    #[test]
    fn an_address_that_has_ended_is_asked_for_once() {
        let mut column = column(&[(10.0, 10.0)]);
        assert!(column.renew(false, FRESH_MS - 1).is_none());
        assert!(column.pictures(0..1, 100, FRESH_MS).is_empty());
        assert_eq!(column.renew(false, FRESH_MS).unwrap().of, source());
        assert!(column.renew(true, FRESH_MS).is_none());
        // Without an answer it is asked for again.
        column.renewed(None, FRESH_MS);
        assert!(column.renew(false, FRESH_MS).is_some());
        let pages = column.pages.clone();
        column.renewed(Some(pages), FRESH_MS);
        assert_eq!(column.pictures(0..1, 100, FRESH_MS).len(), 1);
        assert!(
            column.renew(true, FRESH_MS).is_some(),
            "a picture was refused"
        );
    }
}
