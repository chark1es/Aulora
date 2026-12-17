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
impl Shell {
    pub(super) fn connector(&self, w: &Window) -> impl IntoElement {
        let tick = self.tick.clone();
        let anchor = self.anchor.clone();
        tick.0.set(None);
        anchor.0.set(None);
        let visible =
            self.popup.is_none() && self.directory_overlay.is_none() && self.resizing.is_none();
        let focused = self.tick_focus.is_focused(w) || self.anchor_focus.is_focused(w);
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
                w.paint_quad(quad(
                    anchor,
                    s(1),
                    transparent_black(),
                    px(2.),
                    c(t::THREAD_INK),
                    BorderStyle::Solid,
                ));
                w.paint_quad(quad(
                    tick.inset(s(2)),
                    s(1),
                    transparent_black(),
                    px(3.),
                    c(t::THREAD),
                    BorderStyle::Solid,
                ));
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
                    w.paint_path(path, c(t::THREAD))
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

pub(super) fn fold(background: Color, units: u16) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let a = bounds.origin;
            let b = bounds.bottom_right();
            for (corner, color) in [
                (bounds.top_right(), background),
                (bounds.bottom_left(), t::RULE),
            ] {
                let mut path = PathBuilder::fill();
                path.add_polygon(&[a, corner, b], true);
                if let Ok(path) = path.build() {
                    w.paint_path(path, c(color))
                }
            }
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .w(s(units))
    .h(s(units * 2))
}
