//! The list owns placement. Read both painted endpoints on each frame so a
//! recycled row, clipped anchor or changed layout cannot leave a stale line.
use super::*;
use std::{cell::Cell, rc::Rc};
type PaintedBounds = (Bounds<Pixels>, Bounds<Pixels>);
#[derive(Default, Clone)]
pub(super) struct Endpoint(Rc<Cell<Option<PaintedBounds>>>);
impl Endpoint {
    pub fn marker(&self) -> impl IntoElement {
        let state = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let mask = w.content_mask().bounds;
                if bounds.intersect(&mask) == bounds {
                    state.set(Some((bounds, mask)))
                }
            },
        )
        .absolute()
        .inset_0()
    }
}
fn paint_endpoints(colors: Colors, w: &mut Window, anchor: Bounds<Pixels>, tick: Bounds<Pixels>) {
    w.paint_quad(quad(
        anchor,
        s(1),
        transparent_black(),
        px(2.),
        c(colors.thread_ink),
        BorderStyle::Solid,
    ));
    w.paint_quad(quad(
        tick.inset(s(2)),
        s(1),
        transparent_black(),
        px(3.),
        c(colors.thread),
        BorderStyle::Solid,
    ));
}
impl Shell {
    // Prefer the linked view in this leaf, even when it is behind the source
    // tab. The initial split has one endpoint in each leaf.
    pub(super) fn follow_thread(&mut self, source: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.workspace.root().owner(source) else {
            return;
        };
        self.workspace.focus(owner);
        let route = if self.views.routes[&source] == ROADMAP {
            DESIGN
        } else {
            ROADMAP
        };
        self.visit(route, false, false, false, w, cx);
        let target = self.workspace.current().active();
        if route == DESIGN {
            let Some(timeline) = self.views.timelines.get(&target) else {
                return;
            };
            timeline
                .list
                .scroll_to_reveal_item(997 + usize::from(self.prepended));
            w.focus(&timeline.tick, cx);
        } else {
            let Some(paper) = self.views.papers.get(&target) else {
                return;
            };
            w.focus(&paper.anchor, cx);
        }
    }
    pub(super) fn connector(&self, w: &Window) -> impl IntoElement {
        let colors = self.colors();
        let tick = self.tick.clone();
        let anchor = self.anchor.clone();
        tick.0.set(None);
        anchor.0.set(None);
        let visible =
            self.popup.is_none() && self.directory_overlay.is_none() && self.resizing.is_none();
        let focused = self.views.timelines[&DESIGN].tick.is_focused(w)
            || self.views.papers[&ROADMAP].anchor.is_focused(w);
        canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                let (Some((tick, log)), Some((anchor, page))) = (tick.0.take(), anchor.0.take())
                else {
                    return;
                };
                let from = tick.center();
                let mouse = w.mouse_position();
                let hovered = log.contains(&mouse) && (mouse.y - from.y).abs() <= s(4);
                if !visible || !(focused || hovered || anchor.contains(&mouse)) {
                    return;
                }
                paint_endpoints(colors, w, anchor, tick);
                if (page.left() - log.right()).abs() > px(1.) {
                    return;
                }
                let corner = point(from.x, from.y + s(4));
                let start = point(log.right() - s(6), corner.y);
                let end = point(anchor.left(), anchor.center().y);
                if !log.contains(&corner) || !page.contains(&end) {
                    return;
                }
                let mut path = PathBuilder::stroke(px(2.));
                path.move_to(point(from.x, from.y + s(1)));
                path.line_to(point(from.x, corner.y - s(1)));
                path.curve_to(point(corner.x + s(1), corner.y), corner);
                path.line_to(start);
                path.cubic_bezier_to(
                    end,
                    point(start.x + s(7), start.y),
                    point(end.x - s(7), end.y),
                );
                if let Ok(path) = path.build() {
                    w.paint_path(path, c(colors.thread))
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

pub(super) fn fold(colors: Colors, background: Color, units: u16) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let [top, bottom] = fold_paths(bounds);
            w.paint_path(top, c(background));
            w.paint_path(bottom, c(colors.rule));
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .w(s(units))
    .h(s(units * 2))
}

// GPUI paths use absolute logical coordinates. Keep a bounded cache for
// stationary folds, including several attachments in the same viewport.
fn fold_paths(bounds: Bounds<Pixels>) -> [Path; 2] {
    type Entry = (Bounds<Pixels>, [Path; 2]);
    thread_local! {
        static FOLDS: std::cell::RefCell<std::collections::VecDeque<Entry>> = Default::default();
    }
    FOLDS.with_borrow_mut(|cache| {
        if let Some((_, paths)) = cache.iter().find(|(key, _)| *key == bounds) {
            return paths.clone();
        }
        let paths = [bounds.top_right(), bounds.bottom_left()].map(|corner| {
            let mut path = PathBuilder::fill();
            path.add_polygon(&[bounds.origin, corner, bounds.bottom_right()], true);
            path.build().expect("finite paper fold")
        });
        if cache.len() == 16 {
            cache.pop_front();
        }
        cache.push_back((bounds, paths.clone()));
        paths
    })
}
