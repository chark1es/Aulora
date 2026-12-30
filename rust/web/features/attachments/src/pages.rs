//! The pages of a PDF, which the server draws: of a file, or of what a message or a card
//! carries. Only those near the viewport are in the page. The others keep their room.
use crate::known;
use aulora_api::files::{Action, GetPageText, GetPages, PageSource, PageText, Pages};
use aulora_client_files::pages::{Column, MISSING, ask, without_places};
use aulora_web_client::Link;
use aulora_web_shell::{Shell, again, pause, piece};
use aulora_web_ui::{For, Show, once_drawn};
use leptos::{
    ev::{KeyboardEvent, resize},
    html::Div,
    prelude::*,
    task::spawn_local,
};
use std::{ops::Range, time::Duration};

/// Between two pages and beside them, in pixels.
const GAP: f32 = 12.;
/// How wide a page is, as a part of the frame. The first one fits.
const ZOOMS: [f32; 4] = [1., 1.5, 2., 3.];
/// How often a server that is busy is asked again.
const TRIES: u32 = 5;
/// Pictures that are so many pages away give their memory back.
const FAR: usize = 20;
const GONE: &str = "This page can't be shown now.";
const UNREAD: &str = "The text of this page can't be loaded now.";

/// What the part shows. It is in the context.
#[derive(Clone, Copy)]
struct Paged(Signal<Option<PageSource>>);

/// Draws the pages of a PDF. The server says it if there are none to draw.
pub fn pages(of: Signal<Option<PageSource>>) -> AnyView {
    let known = known();
    provide_context(Paged(of));
    piece(known.shell, known.parts.pages, "stack")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Picture {
    width: u32,
    address: String,
}

/// What this page has of one page of the file.
#[derive(Clone, Debug, Default)]
struct Sheet {
    picture: Option<Picture>,
    /// How often its picture didn't come.
    refused: u8,
    asked: bool,
    text: Option<PageText>,
    /// The text didn't come the last time.
    unread: bool,
}

#[derive(Clone, Copy)]
struct Sheets {
    shell: Shell,
    /// Nothing until the server has said which pages there are.
    column: RwSignal<Option<Column>>,
    problem: RwSignal<Option<String>>,
    all: RwSignal<Vec<Sheet>>,
    /// Nobody could say a new address of the pictures.
    stuck: RwSignal<bool>,
    /// The page that someone is at, and those that are near.
    at: RwSignal<usize>,
    near: RwSignal<Range<usize>>,
    /// Someone went to this page, and the file ended before it was at the top.
    went: StoredValue<Option<(usize, i32)>>,
    /// How wide a page is, in pixels.
    wide: RwSignal<f32>,
    zoom: RwSignal<usize>,
    reading: RwSignal<bool>,
    frame: NodeRef<Div>,
    /// An answer about another file or version doesn't count.
    round: StoredValue<u32>,
}

/// Draws the pages of what is in the context.
pub fn draw(shell: Shell) -> AnyView {
    let Some(Paged(of)) = use_context() else {
        return ().into_any();
    };
    let sheets = Sheets {
        shell,
        column: RwSignal::new(None),
        problem: RwSignal::new(None),
        all: RwSignal::new(vec![]),
        stuck: RwSignal::new(false),
        at: RwSignal::new(0),
        near: RwSignal::new(0..0),
        went: StoredValue::new(None),
        wide: RwSignal::new(0.),
        zoom: RwSignal::new(0),
        reading: RwSignal::new(false),
        frame: NodeRef::new(),
        round: StoredValue::new(0),
    };
    let of = Memo::new(move |_| of.get());
    let open = move |of: Option<PageSource>| {
        if let Some(of) = of {
            sheets.open(of);
        }
    };
    Effect::new(move |_| open(of.get()));
    let resized = window_event_listener(resize, move |_| sheets.look());
    on_cleanup(move || resized.remove());
    let link = shell.link();
    again(
        move || sheets.lacks_something(),
        move || link.get() == Link::Online,
        move || sheets.retry(false),
    );
    let here = Memo::new(move |_| sheets.column.with(Option::is_some));
    let problem = move || {
        let text = sheets.problem.get()?;
        Some(view! {
            <div class="actions">
                <p class="problem" role="alert">
                    {text}
                </p>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| open(of.get_untracked())
                >
                    "Try again"
                </button>
            </div>
        })
    };
    view! {
        <Show when=move || !here.get() && sheets.problem.with(Option::is_none)>
            <p class="hint" role="status">
                "Loading…"
            </p>
        </Show>
        {problem}
        <Show when=move || here.get()>{sheets.draw()}</Show>
    }
    .into_any()
}

impl Sheets {
    fn now(&self) -> i64 {
        i64::try_from(self.shell.live().clock()).unwrap_or(i64::MAX)
    }

    fn is_current(&self, round: u32) -> bool {
        self.round.try_get_value() == Some(round)
    }

    /// Asks for the pages, and again while the server is busy.
    async fn ask(self, question: &GetPages) -> Result<Pages, String> {
        let mut tries = 0;
        loop {
            let answer = self.shell.http().call(GetPages::PATH, question).await;
            tries += 1;
            let failure = match answer {
                Ok(pages) => return Ok(pages),
                Err(failure) => failure,
            };
            match failure.retry_after_ms.filter(|_| tries < TRIES) {
                Some(wait) => pause(Duration::from_millis(wait.clamp(500, 10_000))).await,
                None => return Err(failure.message),
            }
        }
    }

    /// What is there stays until the pages of a newer version are here.
    fn open(self, of: PageSource) {
        self.round.update_value(|round| *round += 1);
        let own = self.round.get_value();
        self.problem.set(None);
        spawn_local(async move {
            let pages = self.ask(&ask(of.clone())).await;
            if !self.is_current(own) {
                return;
            }
            let column = match pages {
                Ok(pages) => Some(Column::new(of, pages, self.now())),
                Err(why) => {
                    self.problem.set(Some(why));
                    None
                }
            };
            let count = column.as_ref().map_or(0, Column::len);
            self.near.set(0..0);
            self.all.set(vec![Sheet::default(); count]);
            self.stuck.set(false);
            self.column.set(column);
            once_drawn(move || self.look());
        });
    }

    /// Asks the column, if there is one.
    fn with<T>(&self, ask: impl FnOnce(&Column) -> T) -> Option<T> {
        self.column
            .try_with_untracked(|column| column.as_ref().map(ask))
            .flatten()
    }

    /// Finds out which pages are near the viewport, and loads them.
    fn look(self) {
        let Some(frame) = self.frame.try_get_untracked().flatten() else {
            return;
        };
        let (view, high) = (frame.client_width() as f32, frame.client_height() as f32);
        // Nothing while the view is hidden.
        if view <= 0. || high <= 0. {
            return;
        }
        let top = frame.scroll_top() as f32;
        let before = self.wide.get_untracked();
        let wide = ((view - 2. * GAP) * ZOOMS[self.zoom.get_untracked()]).max(80.);
        if (before - wide).abs() > 0.5 {
            self.wide.set(wide);
            if before > 0. {
                // The same place stays at the top.
                let page = self.at.get_untracked();
                let place = |wide| self.with(|column| column.top(page, wide, GAP));
                let (old, new) = (place(before), place(wide));
                let new = new.unwrap_or(0.) + (top - old.unwrap_or(0.)) / before * wide;
                once_drawn(move || {
                    if let Some(frame) = self.frame.try_get_untracked().flatten() {
                        frame.set_scroll_top(new.round() as i32);
                        self.look();
                    }
                });
                return;
            }
        }
        let middle = top + high / 3.;
        let seen = self.with(|column| {
            // Between two pages it is one of them.
            let (at, _) = column.visible((middle - GAP, middle), wide, GAP);
            let (near, _) = column.visible((top - high, top + 2. * high), wide, GAP);
            let end = near.end.saturating_sub(1);
            (if at.is_empty() { end } else { at.start }, near)
        });
        let Some((mut at, near)) = seen else { return };
        match self.went.get_value() {
            Some((page, place)) if place == frame.scroll_top() => at = page,
            _ => self.went.set_value(None),
        }
        if self.at.get_untracked() != at {
            self.at.set(at);
        }
        if self.near.get_untracked() != near {
            self.near.set(near);
        }
        self.load();
    }

    fn go(self, page: usize) {
        let wide = self.wide.get_untracked();
        let top = self.with(|column| column.top(page, wide, GAP));
        if let (Some(frame), Some(top)) = (self.frame.get_untracked(), top) {
            frame.set_scroll_top(top.ceil() as i32);
            // It can be less, near the end.
            self.went.set_value(Some((page, frame.scroll_top())));
            self.look();
        }
    }

    /// Gets the pictures and the texts of what is near.
    fn load(self) {
        let near = self.near.get_untracked();
        let width = f64::from(self.wide.get_untracked()) * window().device_pixel_ratio();
        let now = self.now();
        let wanted = self.with(|column| column.pictures(near.clone(), width.ceil() as u32, now));
        let Some(wanted) = wanted else { return };
        if wanted.is_empty() {
            self.renew(false);
        }
        let lacks = |sheet: &Sheet, width: u32| {
            let picture = sheet.picture.as_ref();
            picture.is_none_or(|picture| picture.width < width)
        };
        let is_far = |page: usize| page + FAR < near.start || page > near.end + FAR;
        let changes = self.all.with_untracked(|all| {
            let new = |page: u32, width| {
                all.get(page as usize)
                    .is_some_and(|sheet| lacks(sheet, width))
            };
            let mut old = all.iter().enumerate();
            wanted.iter().any(|one| new(one.page, one.width))
                || old.any(|(page, sheet)| sheet.picture.is_some() && is_far(page))
        });
        if changes {
            self.all.update(|all| {
                for one in wanted {
                    if let Some(sheet) = all.get_mut(one.page as usize)
                        && lacks(sheet, one.width)
                    {
                        sheet.picture = Some(Picture {
                            width: one.width,
                            address: one.path,
                        });
                    }
                }
                for (_, sheet) in all.iter_mut().enumerate().filter(|(page, _)| is_far(*page)) {
                    sheet.picture = None;
                }
            });
        }
        for page in near {
            self.read(page);
        }
    }

    /// The address of the pictures ends after some minutes.
    fn renew(self, refused: bool) {
        let now = self.now();
        let question = self
            .column
            .try_update_untracked(|column| column.as_mut()?.renew(refused, now))
            .flatten();
        let Some(question) = question else { return };
        let own = self.round.get_value();
        spawn_local(async move {
            let pages = self.ask(&question).await.ok();
            if !self.is_current(own) {
                return;
            }
            let came = pages.is_some();
            let now = self.now();
            self.column.try_update_untracked(|column| {
                if let Some(column) = column {
                    column.renewed(pages, now);
                }
            });
            self.stuck.set(!came);
            if came {
                self.load();
            }
        });
    }

    /// A picture didn't come. It is tried once more with a new address.
    fn refused(self, page: usize) {
        self.all.update(|all| {
            if let Some(sheet) = all.get_mut(page) {
                sheet.refused += 1;
                sheet.picture = None;
            }
        });
        self.renew(true);
    }

    /// Whether an answer didn't come that nothing else asks for again. Tracks it.
    fn lacks_something(&self) -> bool {
        self.stuck.get() || self.all.with(|all| all.iter().any(|sheet| sheet.unread))
    }

    /// Asks again for what didn't come. `all` is for a click: also for the pictures that
    /// didn't come from a new address either. What is said about them stays until the answer.
    fn retry(self, all: bool) {
        let refused = |sheet: &Sheet| all && sheet.refused > 1;
        if self.all.with_untracked(|all| all.iter().any(refused)) {
            self.stuck.set(true);
            self.all.update(|all| {
                for sheet in all.iter_mut() {
                    sheet.refused = 0;
                }
            });
        }
        if self.stuck.get_untracked() {
            self.renew(true);
        }
        for page in self.near.get_untracked() {
            self.read(page);
        }
    }

    /// What a page says, for whoever can't see it, or wants to copy from it.
    fn read(self, page: usize) {
        let known = self
            .all
            .with_untracked(|all| all.get(page).is_none_or(|sheet| sheet.asked));
        let question = self.with(|column| {
            let number = u32::try_from(page).ok()?;
            column.readable(page).then(|| column.text(number))
        });
        let Some(question) = question.flatten().filter(|_| !known) else {
            return;
        };
        self.all.update_untracked(|all| all[page].asked = true);
        let own = self.round.get_value();
        spawn_local(async move {
            let http = self.shell.http();
            let text = http
                .call::<PageText>(GetPageText::PATH, &question)
                .await
                .ok();
            if !self.is_current(own) {
                return;
            }
            self.all.update(|all| {
                if let Some(sheet) = all.get_mut(page) {
                    sheet.asked = text.is_some();
                    sheet.unread = text.is_none();
                    sheet.text = text.map(without_places);
                }
            });
        });
    }

    fn count(&self) -> usize {
        self.all.with(Vec::len)
    }

    fn is_unread(&self, page: usize) -> bool {
        self.all
            .with(|all| all.get(page).is_some_and(|sheet| sheet.unread))
    }

    fn try_again(self) -> AnyView {
        view! {
            <button class="button" type="button" on:click=move |_| self.retry(true)>
                "Try again"
            </button>
        }
        .into_any()
    }

    /// The text of a page, or why there is none.
    fn said(self, page: usize) -> String {
        self.all.with(|all| {
            let sheet = all.get(page);
            match sheet.and_then(|sheet| sheet.text.as_ref()) {
                Some(text) if text.text.trim().is_empty() => {
                    "This page has no text, only what is drawn on it.".into()
                }
                Some(text) => text.text.clone(),
                None if sheet.is_some_and(|sheet| sheet.unread) => UNREAD.into(),
                None => "Loading…".into(),
            }
        })
    }

    fn draw(self) -> AnyView {
        let count = Memo::new(move |_| self.count());
        let step = move |on: bool| {
            let (at, last) = (
                self.at.get_untracked(),
                count.get_untracked().saturating_sub(1),
            );
            self.go(if on {
                (at + 1).min(last)
            } else {
                at.saturating_sub(1)
            });
        };
        let zoom = move |on: bool| {
            let now = self.zoom.get_untracked();
            let last = ZOOMS.len() - 1;
            self.zoom.set(if on {
                (now + 1).min(last)
            } else {
                now.saturating_sub(1)
            });
            self.look();
        };
        let keys = move |event: KeyboardEvent| {
            let changed =
                event.alt_key() || event.ctrl_key() || event.meta_key() || event.shift_key();
            // A page that is wider than the frame scrolls to the side, and all others down.
            if changed || self.zoom.get_untracked() > 0 {
                return;
            }
            match event.key().as_str() {
                "ArrowLeft" => step(false),
                "ArrowRight" => step(true),
                _ => return,
            }
            event.prevent_default();
        };
        let button = |words: &'static str, off: Signal<bool>, act: Callback<()>| {
            view! {
                <button
                    class="button"
                    type="button"
                    aria-disabled=move || off.get().to_string()
                    on:click=move |_| act.run(())
                >
                    {words}
                </button>
            }
            .into_any()
        };
        let first = Signal::derive(move || self.at.get() == 0);
        let last = Signal::derive(move || self.at.get() + 1 >= count.get());
        let small = Signal::derive(move || self.zoom.get() == 0);
        let large = Signal::derive(move || self.zoom.get() + 1 == ZOOMS.len());
        let place = move || {
            let count = count.get();
            format!("Page {} of {count}", (self.at.get() + 1).min(count))
        };
        let height = move || {
            self.column.track();
            let (wide, count) = (self.wide.get(), count.get());
            let height = self.with(|column| column.top(count, wide, GAP));
            format!("{}px", height.unwrap_or(0.))
        };
        let one = move |page: usize| self.sheet(page, count.get_untracked());
        view! {
            <div class="actions" role="group" aria-label="Pages">
                {button("Previous page", first, Callback::new(move |()| step(false)))}
                {button("Next page", last, Callback::new(move |()| step(true)))}
                <span class="place-said" role="status">
                    {place}
                </span>
                {button("Smaller", small, Callback::new(move |()| zoom(false)))}
                {button("Larger", large, Callback::new(move |()| zoom(true)))}
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || self.reading.get().to_string()
                    on:click=move |_| self.reading.update(|reading| *reading = !*reading)
                >
                    "Text of this page"
                </button>
            </div>
            <Show when=move || self.reading.get()>
                <div
                    class="source page-text"
                    tabindex="0"
                    role="group"
                    aria-label="Text of this page"
                >
                    {move || self.said(self.at.get())}
                </div>
                <Show when=move || self.is_unread(self.at.get())>
                    <div class="actions">{self.try_again()}</div>
                </Show>
            </Show>
            <div
                class="sheets"
                tabindex="0"
                role="group"
                aria-label="Pages of the file"
                node_ref=self.frame
                on:scroll=move |_| self.look()
                on:keydown=keys
            >
                <ol role="list" style:height=height>
                    <For each=move || self.near.get() key=|page| *page children=one />
                </ol>
            </div>
        }
        .into_any()
    }

    fn sheet(self, page: usize, count: usize) -> AnyView {
        let picture = Memo::new(move |_| {
            self.all
                .with(|all| all.get(page).and_then(|sheet| sheet.picture.clone()))
        });
        let readable = Memo::new(move |_| {
            self.column.track();
            self.with(|column| column.readable(page)) == Some(true)
        });
        let is_broken = Memo::new(move |_| {
            let refused = self
                .all
                .with(|all| all.get(page).map_or(0, |sheet| sheet.refused));
            let is_stuck = self.stuck.get() && picture.with(Option::is_none);
            !readable.get() || refused > 1 || is_stuck
        });
        let lacks = Memo::new(move |_| {
            self.all.with(|all| {
                let text = all.get(page).and_then(|sheet| sheet.text.as_ref());
                text.is_some_and(|text| text.missing)
            })
        });
        let top = move || {
            self.column.track();
            let wide = self.wide.get();
            let top = self.with(|column| column.top(page, wide, GAP));
            format!("{}px", top.unwrap_or(0.))
        };
        let height = move || {
            self.column.track();
            let wide = self.wide.get();
            let height = self.with(|column| column.height(page, wide));
            format!("{}px", height.unwrap_or(0.))
        };
        let drawn = move || {
            if is_broken.get() {
                // The server can't read some pages at all.
                let again = readable.get().then(|| self.try_again());
                return Some(view! { <p class="hint">{GONE} " " {again}</p> }.into_any());
            }
            let address = picture.get()?.address;
            let image = view! { <img src=address alt="" on:error=move |_| self.refused(page) /> };
            Some(image.into_any())
        };
        view! {
            <li
                aria-label=format!("Page {}", page + 1)
                aria-posinset=(page + 1).to_string()
                aria-setsize=count.to_string()
                style:top=top
                style:width=move || format!("{}px", self.wide.get())
                style:height=height
            >
                {drawn}
                <Show when=move || lacks.get()>
                    <p class="hint lacks">{MISSING}</p>
                </Show>
                <div class="spoken">{move || self.said(page)}</div>
            </li>
        }
        .into_any()
    }
}
