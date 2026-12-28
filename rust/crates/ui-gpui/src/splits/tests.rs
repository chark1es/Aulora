use super::*;
use crate::tests::{shell, tree, type_text};
use core::prelude::v1::test;
use std::collections::HashSet;

/// `order` lists the panes from left to right.
fn check(w: &mut Workspace, order: &[Pane]) {
    let n = order.len();
    let count = n as f32;
    let saved = |w: &Workspace| w.snapshot(|tab| tab.0.to_string()).unwrap();
    let before = saved(w);
    for (width, compact) in [
        (count * 320. - 1., true),
        (count * 320., false),
        (count * 400., false),
        (count * 640., false),
    ] {
        let columns = Columns::new(w.root(), width);
        assert_eq!(columns.collapsed(width), compact);
        assert!(columns.iter().map(|(id, _)| id).eq(order.iter().copied()));
        assert_eq!(columns.splits.iter().flatten().count(), n - 1);
        let mut edge = 0.;
        for (i, (_, size)) in columns.iter().enumerate() {
            assert!(size > (width / count).min(400.) - 0.01, "{before} {width}");
            edge += size;
            // One divider on each edge between two panes, none outside.
            let dividers = columns.splits.iter().flatten();
            let here = dividers.filter(|s| (s.x + s.left - edge).abs() < 0.01);
            assert_eq!(here.count(), usize::from(i + 1 < n), "{before} {width}");
        }
        assert!((edge - width).abs() < 0.01);
        // Too narrow to resize. The preferred ratios must outlast this.
        if width <= count * 400. {
            for split in columns.splits.into_iter().flatten() {
                split.resize(w, 0.);
            }
            assert_eq!(saved(w), before);
        }
    }

    let columns = Columns::new(w.root(), count * 640.);
    for split in columns.splits.into_iter().flatten() {
        for left in [split.min, split.max] {
            split.resize(w, left);
            let next = Columns::new(w.root(), count * 640.);
            assert_eq!(next.splits[split.index].unwrap().left, left);
            let mut x = 0.;
            for (old, new) in columns.iter().zip(next.iter()) {
                if x < split.x || x >= split.x + split.width {
                    assert_eq!(old, new, "outside divider {}", split.index);
                }
                x += old.1;
            }
        }
        split.resize(w, split.left);
    }

    for (i, &pane) in order.iter().enumerate() {
        let (left, right) = (order[(i + n - 1) % n], order[(i + 1) % n]);
        assert_eq!(columns.adjacent(pane, true, true), left);
        assert_eq!(columns.adjacent(pane, false, true), right);
        let stop = |end: usize, next: Pane| if i == end { pane } else { next };
        assert_eq!(columns.adjacent(pane, true, false), stop(0, left));
        assert_eq!(columns.adjacent(pane, false, false), stop(n - 1, right));
    }
}

/// The five trees of four panes, and the smaller ones they grow from.
#[test]
fn every_shape_keeps_order_minimums_and_independent_dividers() {
    for (second, third) in [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2)] {
        let mut w = Workspace::new(CHAT, Tab(0));
        let mut order = vec![CHAT];
        check(&mut w, &order);
        for (new, at) in [(1, 0), (2, second), (3, third)] {
            assert!(w.split_leaf(order[at], Pane(new), Tab(new), Axis::Horizontal, 0.4, false));
            order.insert(at + 1, Pane(new));
            check(&mut w, &order);
        }
    }
}

#[test]
fn compact_panes_stay_reachable_and_return_unchanged() {
    const NAMES: [&str; 4] = ["left", "right", "pane.2", "pane.3"];
    let (mut v, s) = shell();
    let widths = |v: &mut VisualTestContext| {
        v.update(|w, cx| {
            let s = s.read(cx);
            s.columns(s.width(w)).iter().collect::<Vec<_>>()
        })
    };
    let visible = |v: &mut VisualTestContext| {
        let tree = tree(v);
        let nodes = tree["nodes"].as_object().unwrap().values();
        nodes
            .filter_map(|n| n["aria"]["tooltip"].as_str())
            .filter_map(|name| NAMES.iter().copied().find(|x| *x == name))
            .collect::<HashSet<_>>()
    };
    let resize = |v: &mut VisualTestContext, workspace: f32| {
        v.simulate_resize(size(px(t::RAIL_WIDTH + workspace), px(900.)));
        v.run_until_parked();
    };

    resize(&mut v, 2000.);
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            // Pane 2 opens at the far left, so IDs and positions differ.
            s.split_tab(THEO, CHAT, true, w, cx);
            s.split_tab(GUIDE, DRIVE, false, w, cx);
            for (index, left) in [(0, 900.), (1, 450.), (2, 600.)] {
                s.columns(2000.).splits[index]
                    .unwrap()
                    .resize(&mut s.workspace, left);
            }
            s.command(Command::Activate(DESIGN), w, cx);
        })
    });
    v.run_until_parked();
    type_text(&mut v, "map");
    let order = [Pane(2), CHAT, DRIVE, Pane(3)];
    let wide = widths(&mut v);
    assert_eq!(
        wide,
        order
            .into_iter()
            .zip([450., 450., 600., 500.])
            .collect::<Vec<_>>()
    );
    assert_eq!(visible(&mut v).len(), 4);

    resize(&mut v, 1279.);
    assert_eq!(visible(&mut v), HashSet::from(["left"]));
    for pane in [DRIVE, Pane(3), Pane(2), CHAT] {
        v.simulate_keystrokes("f6");
        v.run_until_parked();
        assert_eq!(visible(&mut v), HashSet::from([NAMES[pane.0 as usize]]));
        v.update(|w, cx| {
            let s = s.read(cx);
            assert_eq!(s.workspace.focused(), pane);
            assert!(s.panes[&pane].contains_focused(w, cx));
        });
    }

    resize(&mut v, 1280.);
    assert_eq!(visible(&mut v).len(), 4);
    resize(&mut v, 2000.);
    assert_eq!(widths(&mut v), wide);
    v.update(|w, cx| {
        let editor = s.read(cx).editor(DESIGN).read(cx);
        assert_eq!(editor.content, "map");
        assert!(editor.focus_handle(cx).is_focused(w));
    });
}

#[test]
fn swapping_two_panes_keeps_the_divider() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.command(Command::Close(GUIDE), w, cx);
            // After the close, which saves the ratio itself.
            s.resize(700., w, cx);
            s.split_tab(ROADMAP, CHAT, true, w, cx);
            let columns = s.columns(s.width(w));
            assert!(columns.iter().eq([(Pane(2), 700.), (CHAT, 676.)]));
            assert_eq!(s.workspace.current().tabs(), [ROADMAP]);
            // A tab-strip drop collapses the layout until the next split.
            s.resize(600., w, cx);
            s.command(Command::Move(ROADMAP, CHAT, 0), w, cx);
            s.split_tab(ROADMAP, CHAT, false, w, cx);
            assert_eq!(s.columns(1376.).splits[0].unwrap().left, 600.);
        })
    });
}

#[test]
fn moving_a_whole_pane_at_capacity_reuses_its_slot() {
    let (mut v, shell) = shell();
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.split_tab(THEO, CHAT, true, w, cx);
            s.split_tab(GUIDE, DRIVE, false, w, cx);
            let snapshot = s.snapshot(cx).unwrap();
            // Design shares its pane. It would require a fifth slot.
            s.split_tab(DESIGN, DRIVE, false, w, cx);
            assert_eq!(s.snapshot(cx).unwrap(), snapshot);
            s.split_tab(THEO, Pane(3), false, w, cx);
            assert_eq!(s.workspace.current().active(), THEO);
            assert!(
                s.columns(2000.)
                    .iter()
                    .map(|(p, _)| p)
                    .eq([CHAT, DRIVE, Pane(3), Pane(2)])
            );
            assert!(s.snapshot(cx).is_some());
        });
    });
}

/// Everything that a drag does with panes, without one.
#[test]
fn four_panes_are_made_and_joined_from_the_keyboard() {
    let (mut v, s) = shell();
    v.simulate_resize(size(px(2000.), px(900.)));
    let run = |v: &mut VisualTestContext, id: &'static str| {
        v.update(|w, cx| s.update(cx, |s, cx| s.run_command(id, w, cx)));
        v.run_until_parked();
    };
    let panes = |v: &mut VisualTestContext| {
        v.update(|_, cx| {
            let s = s.read(cx);
            let leaves = s.workspace.root().leaves();
            let names = |leaf: &&aulora_workspace::Leaf| leaf.tabs().to_vec();
            let tabs: Vec<_> = leaves.iter().map(names).collect();
            (tabs, s.feedback.announcement)
        })
    };
    let (all, drive) = ([DESIGN, BOARD, THEO, NOTES], vec![ROADMAP, GUIDE]);
    assert_eq!(panes(&mut v).0, [all.to_vec(), drive.clone()]);
    run(&mut v, "split-left");
    run(&mut v, "split-right");
    assert_eq!(panes(&mut v).1, "This pane has only one tab");
    v.update(|w, cx| s.update(cx, |s, cx| s.command(Command::Activate(THEO), w, cx)));
    run(&mut v, "split-right");
    let four = [vec![DESIGN], vec![BOARD, NOTES], vec![THEO], drive.clone()];
    assert_eq!(panes(&mut v).0, four);
    v.update(|w, cx| s.update(cx, |s, cx| s.command(Command::Activate(BOARD), w, cx)));
    run(&mut v, "split-right");
    let (now, said) = panes(&mut v);
    assert_eq!(
        (now, said),
        (four.to_vec(), "Four panes are the most. Try a new window")
    );
    // The menu and Jump offer only what can be done.
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            let offered = |s: &Shell, tab| s.pane_actions(tab);
            assert_eq!(
                offered(s, BOARD),
                ["Move tab to left pane", "Move tab to right pane"]
            );
            assert_eq!(offered(s, DESIGN), ["Move tab to right pane"]);
            s.command(Command::Activate(DESIGN), w, cx);
        })
    });
    run(&mut v, "pane-left");
    assert_eq!(panes(&mut v).1, "There is no pane on that side");
    run(&mut v, "pane-right");
    run(&mut v, "pane-right");
    let joined = [vec![BOARD, NOTES], vec![THEO, DESIGN], drive];
    assert_eq!(panes(&mut v).0, joined);
    v.update(|_, cx| {
        let s = s.read(cx);
        assert_eq!(s.workspace.current().active(), DESIGN);
    });
}

#[test]
fn panes_are_named_by_their_place() {
    let (mut v, s) = shell();
    v.simulate_resize(size(px(2000.), px(900.)));
    let names = |v: &mut VisualTestContext| -> Vec<String> {
        v.run_until_parked();
        let page = tree(v);
        let nodes = crate::tests::manifest::controls(&page);
        ["left", "right", "pane.2"]
            .iter()
            .filter_map(|id| Some(nodes.get(id)?["label"].as_str()?.to_owned()))
            .collect()
    };
    assert_eq!(names(&mut v), ["Left pane, focused", "Right pane"]);
    // The new one opens at the far left.
    v.update(|w, cx| s.update(cx, |s, cx| s.split_tab(THEO, CHAT, true, w, cx)));
    assert_eq!(names(&mut v), ["Pane 2", "Pane 3", "Pane 1, focused"]);
}
