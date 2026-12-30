//! A long list that draws only the rows near its viewport.
//!
//! Rows stay in normal flow and in order, so selection, find and reading order
//! work as in any page. The space of the rows that aren't drawn is a margin on
//! the next one that is.
//!
//! Rows are measured once they are drawn, and earlier rows then turn out
//! taller or shorter than estimated. Correcting the scroll position for that
//! while someone scrolls can stop the scroll in Safari. So the list absorbs
//! the difference as slack above its first row, and settles it once the
//! scrolling pauses.
//!
//! New rows are measured right after they are drawn, before the browser
//! paints. The `ResizeObserver` reports only later changes, such as a loaded
//! image. Drawing more rows from inside its report would make it report again
//! in the same frame, which browsers cut short, so that waits for the next one.
//!
//! The rows aren't a Leptos `<For>`. That moves rows that were already there
//! when others come before them, and a moved element loses focus and selection.
use crate::{Heights, Menu, px};
use leptos::{
    ev::{KeyboardEvent, MouseEvent},
    html::{Div, Ol},
    prelude::*,
    tachys::view::{Mountable, Render, any_view::AnyViewState},
};
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    Element, FocusOptions, HtmlElement, ResizeObserver, ResizeObserverEntry, ScrollIntoViewOptions,
    ScrollLogicalPosition,
};

/// Drawn beyond each edge, in pixels.
const OVERSCAN: f64 = 400.;
/// This close to the end counts as reading the newest row.
const NEAR_END: f64 = 4.;
/// Scrolling has paused when no event came for this long.
const PAUSE: Duration = Duration::from_millis(150);
const ROW: &str = "data-row";

type Callback = Closure<dyn FnMut(js_sys::Array)>;

/// One row in the page.
struct Drawn {
    element: Element,
    state: AnyViewState,
    owner: Owner,
}

struct Inner {
    heights: Heights,
    estimate: f64,
    /// The number of the first row. Numbers never change: earlier rows get
    /// smaller ones.
    first: i64,
    /// Follow the newest row.
    pinned: bool,
    /// Whether the last row is the newest there is. Otherwise the end is only
    /// where loading stopped, and nothing follows it.
    live: bool,
    /// How much lower the rows are drawn than `heights` says.
    slack: f64,
    /// The last known scroll position. Only someone scrolling up gets above it.
    last: f64,
    /// The row that has the focus now. It stays drawn until the focus is
    /// elsewhere, because removing it would leave the focus nowhere.
    focused: Option<i64>,
    /// The height of the viewport at the last look.
    view: i32,
    /// Inside the observer's report.
    reporting: bool,
    /// Ends the present scroll, if there is one.
    pause: Option<TimeoutHandle>,
    observer: Option<(ResizeObserver, Callback)>,
}

impl Inner {
    fn end(&self) -> i64 {
        self.first + self.heights.len() as i64
    }
    fn index(&self, row: i64) -> Option<usize> {
        usize::try_from(row - self.first)
            .ok()
            .filter(|i| *i < self.heights.len())
    }
}

/// The rows of one [`Timeline`]. A copy refers to the same rows.
#[derive(Clone, Copy)]
pub struct Rows {
    inner: StoredValue<Inner, LocalStorage>,
    /// What should be drawn, in order.
    shown: RwSignal<Vec<i64>>,
    /// Those that are drawn, by their numbers and in that order. There are few, so this is a list: a
    /// map would be a copy of all of its code for them.
    drawn: StoredValue<Vec<(i64, Drawn)>, LocalStorage>,
    /// Counts changes of position that `shown` doesn't tell.
    moved: RwSignal<u32>,
    /// The one row that Tab reaches. It stays drawn wherever the list scrolls.
    active: RwSignal<Option<i64>>,
    early: RwSignal<bool>,
    late: RwSignal<bool>,
    seen: RwSignal<Option<i64>>,
    frame: NodeRef<Div>,
    list: NodeRef<Ol>,
}

impl Rows {
    pub fn new(count: usize, estimate: f64) -> Self {
        Self {
            inner: StoredValue::new_local(Inner {
                heights: Heights::new(count, estimate),
                estimate,
                first: 0,
                pinned: true,
                live: true,
                slack: 0.,
                last: 0.,
                focused: None,
                view: 0,
                reporting: false,
                pause: None,
                observer: None,
            }),
            shown: RwSignal::new(vec![]),
            drawn: StoredValue::new_local(vec![]),
            moved: RwSignal::new(0),
            active: RwSignal::new(None),
            early: RwSignal::new(false),
            late: RwSignal::new(false),
            seen: RwSignal::new(None),
            frame: NodeRef::new(),
            list: NodeRef::new(),
        }
    }

    /// Adds rows after the newest one. The view moves only if it was there.
    pub fn append(&self, count: usize) {
        self.keep_place(|inner| inner.heights.append(count));
    }

    /// Adds rows before the first one. What is on screen stays in place.
    pub fn prepend(&self, count: usize) {
        self.keep_place(|inner| {
            inner.heights.prepend(count);
            inner.first -= count as i64;
        });
    }

    /// Replaces every row, and returns the first one's number. Numbers aren't
    /// used twice, so a row never shows what an earlier one held.
    pub fn reset(&self, count: usize) -> i64 {
        self.active.set(None);
        self.inner.update_value(|i| {
            i.first = i.end();
            i.heights = Heights::new(count, i.estimate);
            i.slack = 0.;
            i.pinned = i.live;
        });
        self.settle();
        self.inner.with_value(|i| i.first)
    }

    /// The first row is close. Load what comes before it.
    pub fn near_start(&self) -> Signal<bool> {
        self.early.into()
    }

    /// The last row is close. Load what comes after it, if anything does.
    pub fn near_end(&self) -> Signal<bool> {
        self.late.into()
    }

    /// The last row that is wholly on screen, or that fills it.
    pub fn seen(&self) -> Signal<Option<i64>> {
        self.seen.into()
    }

    /// Whether the last row is the newest there is. Call it before the change
    /// that makes it so.
    pub fn set_live(&self, live: bool) {
        self.inner.update_value(|i| {
            i.live = live;
            i.pinned &= live;
        });
    }

    /// Goes to the newest row and follows it.
    pub fn follow(&self) {
        self.inner.update_value(|i| i.pinned = i.live);
        self.settle();
    }

    fn position(&self) -> f64 {
        self.frame.get_untracked().map_or(0., |frame| {
            // web-sys rounds this to whole pixels, and the error adds up.
            js_sys::Reflect::get(&frame, &JsValue::from_str("scrollTop"))
                .ok()
                .and_then(|top| top.as_f64())
                .unwrap_or(0.)
        })
    }

    /// The last position that still scrolls down.
    fn end(&self) -> f64 {
        self.frame.get_untracked().map_or(0., |frame| {
            f64::from(frame.scroll_height() - frame.client_height())
        })
    }

    fn scroll_to(&self, position: f64) {
        if (position - self.position()).abs() > 0.01
            && let Some(frame) = self.frame.get_untracked()
        {
            frame.scroll_to_with_x_and_y(0., position);
        }
        let last = self.position();
        self.inner.update_value(|i| i.last = last);
    }

    /// Changes heights without moving the first visible row.
    fn keep_place(&self, change: impl FnOnce(&mut Inner)) {
        let position = self.position();
        let mut scrolling = false;
        self.inner.update_value(|inner| {
            let top = position - inner.slack;
            let anchor = inner.heights.at(top);
            let row = inner.first + anchor as i64;
            let inside = top - inner.heights.top(anchor);
            change(inner);
            if let Some(index) = inner.index(row) {
                inner.slack = position - inner.heights.top(index) - inside;
            }
            scrolling = inner.pause.is_some() && !inner.pinned;
        });
        if scrolling {
            self.stretch();
            self.draw();
        } else {
            self.settle();
        }
    }

    /// Gives the list its whole height now, because a scroll position beyond
    /// the present height would be cut off.
    fn stretch(&self) {
        let total = self.inner.with_value(|i| i.heights.total() + i.slack);
        if let Some(list) = self.list.get_untracked() {
            let list: &HtmlElement = &list;
            let _ = list.style().set_property("--height", &px(total));
        }
    }

    /// Turns the slack into a scroll position. Nothing on screen moves.
    fn level(&self) {
        let slack = self.inner.with_value(|i| i.slack);
        let target = self.position() - slack;
        self.inner.update_value(|i| i.slack = 0.);
        self.stretch();
        self.scroll_to(target);
    }

    fn settle(&self) {
        self.level();
        if self.inner.with_value(|i| i.pinned) {
            self.scroll_to(self.end());
        }
        self.draw();
    }

    /// Whether they have a place in the page now. Something else can have taken it, as a thread
    /// does with its channel on a narrow page.
    pub fn is_drawn(&self) -> bool {
        let frame = self.frame.try_get_untracked().flatten();
        frame.is_some_and(|frame| frame.client_height() > 0)
    }

    fn draw(&self) {
        let Some(frame) = self.frame.get_untracked() else {
            return;
        };
        if self.inner.with_value(|i| i.reporting) {
            self.moved.update(|n| *n = n.wrapping_add(1));
            let rows = *self;
            request_animation_frame(move || {
                if rows.alive() {
                    rows.draw();
                }
            });
            return;
        }
        let top = self.position() - self.inner.with_value(|i| i.slack);
        let bottom = top + f64::from(frame.client_height());
        let rows: Vec<i64> = self.inner.with_value(|inner| {
            if inner.heights.is_empty() {
                return vec![];
            }
            let from = inner.first + inner.heights.at(top - OVERSCAN) as i64;
            let to = inner.first + inner.heights.at(bottom + OVERSCAN) as i64;
            let mut rows: Vec<i64> = (from..=to).collect();
            let kept = [self.active.get_untracked(), inner.focused].into_iter();
            for row in kept.flatten().filter(|row| inner.index(*row).is_some()) {
                if let Err(at) = rows.binary_search(&row) {
                    rows.insert(at, row);
                }
            }
            rows
        });
        let early = top < 2. * f64::from(frame.client_height());
        if self.early.get_untracked() != early {
            self.early.set(early);
        }
        let (late, seen) = self.inner.with_value(|inner| {
            if inner.heights.is_empty() || frame.client_height() == 0 {
                return (false, None);
            }
            let left = inner.heights.total() - bottom;
            let row = inner.heights.at(bottom);
            let whole = inner.heights.top(row + 1) <= bottom + 1. || inner.heights.top(row) <= top;
            let seen = if whole { Some(row) } else { row.checked_sub(1) };
            let seen = seen.map(|row| inner.first + row as i64);
            (left < 2. * f64::from(frame.client_height()), seen)
        });
        if self.late.get_untracked() != late {
            self.late.set(late);
        }
        if self.seen.get_untracked() != seen {
            self.seen.set(seen);
        }
        if self.shown.with_untracked(|shown| *shown != rows) {
            self.shown.set(rows);
            // Runs after the effects that draw them.
            let rows = *self;
            queue_microtask(move || {
                if rows.alive() {
                    rows.measure();
                }
            });
        }
        self.moved.update(|n| *n = n.wrapping_add(1));
    }

    /// Brings the page in line with `rows`. A row that stays isn't touched.
    fn sync(&self, rows: &[i64], parent: &Owner, item: &impl Fn(i64) -> AnyView) {
        let Some(list) = self.list.get_untracked() else {
            return;
        };
        let list: &Element = &list;
        // Taken out, because drawing a row runs code that can use the store.
        let before = self.drawn.try_update_value(std::mem::take);
        let mut drawn = Vec::with_capacity(rows.len());
        for (number, mut row) in before.unwrap_or_default() {
            if rows.binary_search(&number).is_ok() {
                drawn.push((number, row));
            } else {
                row.state.unmount();
                row.owner.cleanup();
            }
        }
        let mut next: Option<Element> = None;
        for number in rows.iter().rev() {
            let at = match drawn.binary_search_by_key(number, |(own, _)| *own) {
                Ok(at) => at,
                Err(at) => {
                    let owner = parent.child();
                    let mut state = owner.with(|| item(*number).build());
                    state.mount(list, next.as_ref().map(AsRef::as_ref));
                    let Some(element) = state.elements().into_iter().next() else {
                        continue;
                    };
                    self.watch(&element);
                    let row = Drawn {
                        element,
                        state,
                        owner,
                    };
                    drawn.insert(at, (*number, row));
                    at
                }
            };
            next = Some(drawn[at].1.element.clone());
        }
        self.drawn.try_set_value(drawn);
    }

    /// The list can be gone before its last callback.
    fn alive(&self) -> bool {
        self.inner.try_with_value(|_| ()).is_some()
    }

    fn measure(&self) {
        let mut heights = vec![];
        let mut next = self
            .list
            .get_untracked()
            .and_then(|list| list.first_element_child());
        while let Some(element) = next {
            heights.extend(height(&element));
            next = element.next_element_sibling();
        }
        self.learn(&heights);
    }

    /// Corrects the heights that differ, if any.
    fn learn(&self, heights: &[(i64, f64)]) {
        // Without a viewport nothing has its real size.
        if self
            .frame
            .get_untracked()
            .is_none_or(|f| f.client_height() == 0)
        {
            return;
        }
        let new: Vec<(usize, f64)> = self.inner.with_value(|inner| {
            let changed = |(row, height): &(i64, f64)| {
                let index = inner.index(*row)?;
                let known = inner.heights.get(index)?;
                ((known - height).abs() > 0.05).then_some((index, *height))
            };
            heights.iter().filter_map(changed).collect()
        });
        if !new.is_empty() {
            self.keep_place(|inner| {
                for (index, height) in new {
                    inner.heights.set(index, height);
                }
            });
        }
    }

    /// The space above a drawn row.
    fn gap(&self, row: i64) -> f64 {
        self.moved.track();
        self.shown.with(|shown| {
            let before = shown
                .binary_search(&row)
                .ok()
                .and_then(|at| at.checked_sub(1))
                .map(|at| shown[at]);
            self.inner.with_value(|inner| {
                let Some(index) = inner.index(row) else {
                    return 0.;
                };
                // The first drawn row also carries the slack.
                let end = before
                    .and_then(|r| inner.index(r))
                    .map_or(-inner.slack, |i| inner.heights.top(i + 1));
                (inner.heights.top(index) - end).max(0.)
            })
        })
    }

    fn scrolled(&self) {
        let (position, end) = (self.position(), self.end());
        let mut level = false;
        self.inner.update_value(|i| {
            // Rows that turn out taller move the end away without anyone
            // scrolling, so only a move up stops following it.
            if position >= end - NEAR_END {
                i.pinned = i.live;
            } else if position < i.last - 1. {
                i.pinned = false;
            }
            i.last = position;
            // The slack must be gone before the first row is reached.
            level = i.slack != 0. && position.min(position - i.slack) < OVERSCAN;
        });
        self.pause_later();
        if level {
            self.level();
        }
        self.draw();
    }

    fn pause_later(&self) {
        let rows = *self;
        let next = set_timeout_with_handle(
            move || {
                // The list can be gone by now.
                if rows.inner.try_update_value(|i| i.pause = None).is_some() {
                    rows.settle();
                }
            },
            PAUSE,
        );
        self.inner.update_value(|i| {
            if let Some(earlier) = std::mem::replace(&mut i.pause, next.ok()) {
                earlier.clear();
            }
        });
    }

    fn resized(&self, entries: &js_sys::Array) {
        let mut heights = vec![];
        for entry in entries.iter() {
            let target = entry.unchecked_into::<ResizeObserverEntry>().target();
            if target.is_connected() {
                heights.extend(height(&target));
            } else {
                self.inner.with_value(|i| {
                    if let Some((observer, _)) = &i.observer {
                        observer.unobserve(&target);
                    }
                });
            }
        }
        let view = self
            .frame
            .get_untracked()
            .map_or(0, |frame| frame.client_height());
        let resized = self.inner.with_value(|i| i.view != view) && view > 0;
        self.inner.update_value(|i| {
            i.reporting = true;
            i.view = view;
        });
        self.learn(&heights);
        if resized {
            self.keep_place(|_| {});
        }
        self.inner.update_value(|i| i.reporting = false);
    }

    fn watch(&self, element: &Element) {
        self.inner.with_value(|i| {
            if let Some((observer, _)) = &i.observer {
                observer.observe(element);
            }
        });
    }

    fn start(&self) {
        let rows = *self;
        let callback = Callback::new(move |entries: js_sys::Array| {
            if rows.alive() {
                rows.resized(&entries);
            }
        });
        if let Ok(observer) = ResizeObserver::new(callback.as_ref().unchecked_ref()) {
            self.inner
                .update_value(|i| i.observer = Some((observer, callback)));
        }
        if let Some(frame) = self.frame.get_untracked() {
            let view = frame.client_height();
            self.inner.update_value(|i| i.view = view);
            self.watch(&frame);
        }
        self.settle();
    }

    fn stop(&self) {
        self.inner.try_update_value(|i| {
            if let Some((observer, _)) = i.observer.take() {
                observer.disconnect();
            }
            if let Some(pause) = i.pause.take() {
                pause.clear();
            }
        });
        self.drawn.try_set_value(vec![]);
    }

    fn tab_stop(&self) -> Option<i64> {
        self.active
            .get()
            .or_else(|| self.shown.with(|shown| shown.last().copied()))
    }

    /// The row that a menu was asked for: see [`Menu::asked`].
    pub fn asked(&self, event: &MouseEvent) -> Option<(i64, HtmlElement)> {
        let row = Menu::asked(event, &format!("[{ROW}]"))?;
        Some((number(&row)?, row))
    }

    fn key(&self, event: &KeyboardEvent) {
        if event.shift_key() || event.ctrl_key() || event.alt_key() || event.meta_key() {
            return;
        }
        // Keys inside a row's own controls belong to them.
        let Some(row) = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|e| number(&e))
        else {
            return;
        };
        // The focus follows on the next frame. Until then, a quick second key
        // goes on from where the first one leads.
        let row = self.active.get_untracked().unwrap_or(row);
        let (first, last) = self.inner.with_value(|i| (i.first, i.end() - 1));
        let target = match event.key().as_str() {
            "ArrowUp" => row - 1,
            "ArrowDown" => row + 1,
            "Home" => first,
            "End" => last,
            _ => return,
        };
        event.prevent_default();
        self.focus(target.clamp(first, last));
    }

    /// Draws the row, then focuses it and brings it into view.
    pub fn focus(&self, row: i64) {
        self.active.set(Some(row));
        // Following the newest row would pull the view away from this one.
        self.inner
            .update_value(|i| i.pinned = i.live && row == i.end() - 1);
        self.settle();
        let rows = *self;
        // The row exists in the page once the pending effects have run.
        request_animation_frame(move || {
            let Some(frame) = rows.frame.try_get_untracked().flatten() else {
                return;
            };
            // A later key already leads elsewhere.
            if rows.active.get_untracked() != Some(row) {
                return;
            }
            let Ok(Some(element)) = frame.query_selector(&format!("[{ROW}=\"{row}\"]")) else {
                return;
            };
            let quietly = FocusOptions::new();
            quietly.set_prevent_scroll(true);
            let element: HtmlElement = element.unchecked_into();
            let _ = element.focus_with_options(&quietly);
            let nearest = ScrollIntoViewOptions::new();
            nearest.set_block(ScrollLogicalPosition::Nearest);
            element.scroll_into_view_with_scroll_into_view_options(&nearest);
            let (last, end) = (rows.position(), rows.end());
            rows.inner.update_value(|i| {
                i.last = last;
                i.pinned = i.live && last >= end - NEAR_END;
            });
        });
    }
}

fn height(row: &Element) -> Option<(i64, f64)> {
    Some((number(row)?, row.get_bounding_client_rect().height()))
}

fn number(element: &Element) -> Option<i64> {
    element.get_attribute(ROW)?.parse().ok()
}

/// `row` draws what is inside one row. Its number is what [`Rows`] gave it:
/// the first `count` rows are `0..count`.
#[component]
pub fn Timeline(
    rows: Rows,
    #[prop(into)] label: Signal<String>,
    row: impl Fn(i64) -> AnyView + Send + Sync + 'static,
) -> impl IntoView {
    Effect::new(move |_| rows.start());
    on_cleanup(move || rows.stop());
    let item = move |number: i64| {
        let position = move || {
            rows.moved.track();
            rows.inner
                .with_value(|i| (number - i.first + 1, i.heights.len()))
        };
        let content = row(number);
        view! {
            <li
                data-row=number.to_string()
                tabindex=move || if rows.tab_stop() == Some(number) { "0" } else { "-1" }
                aria-posinset=move || position().0.to_string()
                aria-setsize=move || position().1.to_string()
                style=("--gap", move || px(rows.gap(number)))
                on:focusin=move |_| {
                    rows.inner.update_value(|i| i.focused = Some(number));
                    rows.active.set(Some(number));
                }
                on:focusout=move |_| {
                    rows.inner.update_value(|i| {
                        if i.focused == Some(number) {
                            i.focused = None;
                        }
                    });
                }
            >
                {content}
            </li>
        }
        .into_any()
    };
    let owner = Owner::current().expect("a component has an owner");
    Effect::new(move |_| rows.sync(&rows.shown.get(), &owner, &item));
    view! {
        // Firefox makes every scroller a tab stop. The rows already are one.
        <div
            class="timeline"
            tabindex="-1"
            node_ref=rows.frame
            on:scroll=move |_| rows.scrolled()
        >
            // Safari drops the role of a list without markers unless it is named.
            <ol
                role="list"
                aria-label=label
                node_ref=rows.list
                on:keydown=move |event| rows.key(&event)
            ></ol>
        </div>
    }
}
