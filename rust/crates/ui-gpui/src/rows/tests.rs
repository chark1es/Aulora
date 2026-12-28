//! The list against a plain model of the same rows, and limits on how much one
//! frame may do. The limits count rows, not milliseconds, so they hold on any
//! machine and fail as soon as a frame visits the whole conversation.
use super::*;
use core::prelude::v1::test;

/// Rows of very different heights, as in a conversation with files.
fn tall(id: u64) -> f32 {
    [20., 38., 64., 38., 20., 412., 86., 38., 1210., 20., 64.][(id % 11) as usize] + (id % 7) as f32
}

/// Where each row was drawn, by ID, as its top and bottom.
type Drawn = Rc<RefCell<std::collections::BTreeMap<u64, (f32, f32)>>>;

struct Feed {
    drawn: Drawn,
    list: ListState,
    ids: Rc<RefCell<Vec<u64>>>,
    focus: Vec<FocusHandle>,
    width: Pixels,
}
impl Render for Feed {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (ids, focus) = (self.ids.clone(), self.focus.clone());
        let drawn = self.drawn.clone();
        drawn.borrow_mut().clear();
        let row = move |index: usize, _: &mut Window, _: &mut App| {
            let id = ids.borrow()[index];
            let drawn = drawn.clone();
            // Runs only for rows that are placed, and not for measured ones.
            let place = canvas(
                move |bounds, _, _| {
                    let place = (bounds.top().as_f32(), bounds.bottom().as_f32());
                    drawn.borrow_mut().insert(id, place);
                },
                |_, (), _, _| (),
            );
            div()
                .id(("row", index))
                .w_full()
                .h(px(tall(id)))
                .when_some(focus.get(id as usize), |x, focus| x.track_focus(focus))
                .child(place.size_full())
                .into_any_element()
        };
        div()
            .size_full()
            .child(list(self.list.clone(), row).w(self.width).h(px(800.)))
    }
}

struct Rig {
    v: VisualTestContext,
    feed: Entity<Feed>,
    list: ListState,
}
impl Rig {
    /// `focusable` gives the first rows a focus handle.
    fn new(count: u64, focusable: u64) -> Self {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(800.)), |_, cx| Feed {
            drawn: Drawn::default(),
            list: ListState::new(0, px(120.)),
            ids: Rc::new(RefCell::new((0..count).collect())),
            focus: (0..focusable).map(|_| cx.focus_handle()).collect(),
            width: px(700.),
        });
        let feed = window.update(&mut cx, |_, _, cx| cx.entity()).unwrap();
        let list = feed.read_with(&cx, |feed, _| {
            let rows = (0..count).map(|id| (id.into(), feed.focus.get(id as usize).cloned()));
            feed.list.splice_rows(0..0, rows);
            feed.list.clone()
        });
        let mut rig = Self {
            v: VisualTestContext::from_window(window.into(), &cx),
            feed,
            list,
        };
        rig.frame();
        rig.list.take_work();
        rig
    }

    /// Like the wheel. At the end the list's own offset is below the content.
    fn scroll(&mut self, distance: f32) {
        let end = self.list.logical_scroll_top().item_ix == self.list.item_count();
        let below = if end { 800. } else { 0. };
        self.list.scroll_by(px(distance - below));
    }

    /// Draws one frame and returns what it cost.
    fn frame(&mut self) -> Work {
        self.v.run_until_parked();
        self.list.take_work();
        self.v.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx)
        });
        self.list.take_work()
    }

    fn insert(&mut self, at: usize, ids: Range<u64>) {
        self.feed.read_with(&self.v, |feed, _| {
            drop(feed.ids.borrow_mut().splice(at..at, ids.clone()));
        });
        self.list
            .splice_rows(at..at, ids.map(|id| (id.into(), None)));
    }

    /// Which row is where on screen, from the top of the view down.
    fn shown(&self) -> Vec<(u64, f32)> {
        let view = self.list.viewport_bounds();
        let (top, bottom) = (view.top().as_f32(), view.bottom().as_f32());
        self.feed.read_with(&self.v, |feed, _| {
            let drawn = feed.drawn.borrow();
            let mut shown: Vec<_> = drawn
                .iter()
                .filter(|(_, place)| place.1 > top && place.0 < bottom)
                .map(|(id, place)| (*id, place.0))
                .collect();
            shown.sort_by(|a, b| a.1.total_cmp(&b.1));
            shown
        })
    }
}

/// No frame may touch more rows than fit in the view and the overdraw. The
/// shortest rows are 20 px, so at most 40 fit in 800 px.
const LIMIT: Work = Work {
    rendered: 60,
    searched: 140,
};
fn assert_small(work: Work, what: &str) {
    assert!(
        work.rendered <= LIMIT.rendered && work.searched <= LIMIT.searched,
        "{what}: {work:?}"
    );
}

#[test]
fn a_frame_costs_the_same_in_a_conversation_of_any_length() {
    // Multiples of 77, so that both end with the same heights.
    let costs = [1_001, 100_100].map(|count| {
        let mut rig = Rig::new(count, count);
        let mut costs = vec![];
        for step in 0..200 {
            // Up through rows that were never measured, then back down.
            let distance = if step < 120 { -310. } else { 450. };
            rig.scroll(distance);
            let work = rig.frame();
            assert_small(work, "scrolling");
            costs.push(work);
        }
        // Resizing a pane gives every frame a new width.
        for step in 0..60 {
            rig.feed.update(&mut rig.v, |feed, cx| {
                feed.width = px(700. - step as f32);
                cx.notify();
            });
            let work = rig.frame();
            assert_small(work, "resizing");
            costs.push(work);
        }
        for step in 0..30 {
            let index = (step * 7919 % count) as usize;
            rig.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            assert_small(rig.frame(), "jumping");
        }
        for _ in 0..30 {
            let end = rig.list.item_count();
            let id = end as u64;
            rig.insert(end, id..id + 1);
            assert_small(rig.frame(), "arriving");
        }
        costs
    });
    assert_eq!(costs[0], costs[1], "the cost depends on the length");
}

#[test]
fn a_change_of_focus_searches_once_and_not_on_every_frame() {
    let mut rig = Rig::new(100_000, 100_000);
    let focus = rig.feed.read_with(&rig.v, |feed, _| feed.focus[3].clone());
    rig.v.update(|w, cx| w.focus(&focus, cx));
    // The row is far out of view. It is found and drawn, so its keys work.
    rig.v.run_until_parked();
    rig.frame();
    assert!(rig.v.update(|w, _| focus.is_rendered(w)));
    for _ in 0..20 {
        rig.scroll(-40.);
        assert_small(rig.frame(), "focus out of view");
        assert!(rig.v.update(|w, _| focus.is_rendered(w)));
    }
    // Focus outside the list isn't looked for again and again either.
    let elsewhere = rig.v.update(|_, cx| cx.focus_handle());
    rig.v.update(|w, cx| w.focus(&elsewhere, cx));
    rig.v.run_until_parked();
    rig.frame();
    for _ in 0..20 {
        assert_small(rig.frame(), "focus elsewhere");
    }
}

#[test]
fn history_loaded_above_does_not_move_what_is_being_read() {
    let mut rig = Rig::new(5_000, 0);
    // Short rows from here on, so that several are in view.
    rig.list.scroll_to(ListOffset {
        item_ix: 44,
        offset_in_item: px(13.),
    });
    rig.frame();
    let before = rig.shown();
    assert!(before.len() > 3);
    for batch in 1..=20 {
        rig.insert(0, batch * 10_000..batch * 10_000 + 50);
        assert_small(rig.frame(), "prepending");
        assert_eq!(rig.shown(), before, "batch {batch}");
    }
    // Neither do messages that arrive below.
    let end = rig.list.item_count();
    rig.insert(end, 900_000..900_200);
    rig.frame();
    assert_eq!(rig.shown(), before);
}

#[test]
fn the_end_is_followed_until_the_reader_leaves_it() {
    let mut rig = Rig::new(3_000, 0);
    let last = |rig: &Rig| rig.shown().last().unwrap().0;
    assert_eq!(last(&rig), 2_999);
    rig.insert(3_000, 3_000..3_010);
    rig.frame();
    assert_eq!(last(&rig), 3_009);
    rig.scroll(-900.);
    rig.frame();
    let before = rig.shown();
    rig.insert(3_010, 3_010..3_020);
    rig.frame();
    assert_eq!(rig.shown(), before);
}

#[test]
fn what_is_in_view_is_known_also_at_the_end() {
    let mut rig = Rig::new(3_000, 0);
    let seen = |rig: &Rig| {
        // The rows are in the order of their IDs.
        let shown = rig.shown();
        shown[0].0 as usize..shown[shown.len() - 1].0 as usize + 1
    };
    assert_eq!(rig.list.in_view(), seen(&rig));
    assert_eq!(rig.list.in_view().end, 3_000);
    for delta in [-300., -5_000., 700.] {
        rig.scroll(delta);
        rig.frame();
        assert_eq!(rig.list.in_view(), seen(&rig), "{delta}");
    }
    // Few rows, which don't fill the list.
    let few = Rig::new(3, 0);
    assert_eq!(few.list.in_view(), 0..3);
}

#[test]
fn rows_sit_exactly_below_each_other_after_any_change() {
    let mut rig = Rig::new(2_000, 0);
    let mut seed = 7_u64;
    let mut random = |most: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % most
    };
    let mut fresh = 100_000;
    for step in 0..400 {
        let count = rig.list.item_count() as u64;
        match random(6) {
            0 => rig.scroll(random(4_000) as f32 - 2_000.),
            1 => rig.list.scroll_to_reveal_item(random(count) as usize),
            2 => rig.list.scroll_to_end(),
            3 => {
                let many = 1 + random(30);
                rig.insert(random(count + 1) as usize, fresh..fresh + many);
                fresh += many;
            }
            4 => {
                let at = random(count - 20) as usize;
                rig.feed.read_with(&rig.v, |feed, _| {
                    drop(feed.ids.borrow_mut().drain(at..at + 20));
                });
                rig.list.splice(at..at + 20, 0);
            }
            _ => rig.list.revise(random(count) as usize),
        }
        rig.frame();
        let shown = rig.shown();
        let view = rig.list.viewport_bounds();
        assert!(
            shown[0].1 <= view.top().as_f32() + 0.01,
            "step {step}: gap above"
        );
        for pair in shown.windows(2) {
            let height = pair[1].1 - pair[0].1;
            assert!(
                (height - tall(pair[0].0)).abs() < 0.02,
                "step {step}: {pair:?}"
            );
        }
        let (id, top) = shown[shown.len() - 1];
        assert!(
            top + tall(id) >= view.bottom().as_f32() - 0.02,
            "step {step}: gap below"
        );
    }
}

#[test]
fn a_width_seen_before_needs_no_new_measurements_out_of_view() {
    let mut rig = Rig::new(2_000, 0);
    let at = |rig: &mut Rig, width: f32| {
        rig.feed.update(&mut rig.v, |feed, cx| {
            feed.width = px(width);
            cx.notify();
        });
        rig.frame().rendered
    };
    let first = at(&mut rig, 500.);
    at(&mut rig, 700.);
    let again = at(&mut rig, 500.);
    let shown = rig.shown().len();
    assert!(
        first >= again && again <= shown + 1,
        "{first} then {again}, {shown} shown"
    );
}

#[test]
fn a_list_from_the_top_stays_there_when_rows_are_added() {
    let mut rig = Rig::new(2, 0);
    let _ = rig.list.clone().from_top();
    rig.frame();
    let top = rig.list.viewport_bounds().top().as_f32();
    assert_eq!(rig.shown()[0], (0, top), "a short list isn't at the bottom");
    assert_eq!(rig.list.in_view(), 0..2);
    rig.insert(2, 2..3);
    rig.frame();
    assert_eq!((rig.shown()[0], rig.list.in_view()), ((0, top), 0..3));
    rig.insert(3, 3..200);
    rig.frame();
    assert_eq!(rig.shown()[0], (0, top));
    assert_eq!(rig.list.in_view().start, 0);
    // The end is no other place than the rest.
    rig.list.scroll_to_end();
    rig.frame();
    let (id, before) = rig.shown()[0];
    assert!(rig.shown().iter().any(|(id, _)| *id == 199));
    rig.insert(200, 200..210);
    let work = rig.frame();
    let (same, after) = rig.shown()[0];
    assert!(same == id && (after - before).abs() < 0.02);
    assert_small(work, "rows were added below");
}

#[test]
fn a_list_from_the_top_is_filled_from_its_beginning() {
    // As a view does it: the rows arrive later than the list.
    let mut rig = Rig::new(0, 0);
    let _ = rig.list.clone().from_top();
    rig.frame();
    rig.insert(0, 0..500);
    rig.frame();
    let top = rig.list.viewport_bounds().top().as_f32();
    assert_eq!(rig.shown()[0], (0, top));
    assert_eq!(rig.list.in_view().start, 0);
    // Whoever is at the top sees what is new there.
    rig.insert(0, 500..501);
    rig.frame();
    assert_eq!(rig.shown()[0], (500, top));
    // Further down, what someone looks at stays.
    rig.scroll(3_000.);
    rig.frame();
    let before = rig.shown()[0];
    rig.insert(0, 501..510);
    rig.frame();
    let after = rig.shown()[0];
    assert!(after.0 == before.0 && (after.1 - before.1).abs() < 0.02);
}
