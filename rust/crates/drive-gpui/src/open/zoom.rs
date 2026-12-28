//! How large a picture is shown. It fits into the window until somebody wants to see more of it, and
//! then it can be scrolled. The names and the keys are those of the pages of a PDF.

use std::sync::Arc;

use gpui::{ObjectFit, RenderImage, ScrollHandle, img, point};

use super::*;

/// Pixels of the window for each one of the picture.
const STEPS: [f32; 10] = [0.05, 0.1, 0.25, 0.5, 0.75, 1., 1.5, 2., 4., 8.];
/// What is free around it.
const EDGE: f32 = 16.;
/// How far an arrow key goes.
const STEP: f32 = 60.;

#[derive(Default)]
pub(super) struct Zoom {
    /// Nothing while it fits.
    scale: Option<f32>,
    scroll: ScrollHandle,
}

/// The scale at which all of it is in view. A small one isn't made larger.
fn fit(own: (f32, f32), room: (f32, f32)) -> f32 {
    let free = |room: f32| (room - 2. * EDGE).max(1.);
    let scale = (free(room.0) / own.0.max(1.)).min(free(room.1) / own.1.max(1.));
    scale.min(1.)
}

/// The next larger or smaller step. Nothing at either end.
fn next(now: f32, larger: bool) -> Option<f32> {
    let mut steps = STEPS.into_iter();
    if larger {
        steps.find(|step| *step > now * 1.01)
    } else {
        steps.rev().find(|step| *step < now * 0.99)
    }
}

/// Where to scroll, so that what was in the middle stays there. Along one side: `offset` is how far
/// it was scrolled, as a number below zero, and `old` and `new` are its lengths. What is shorter than
/// the room stands in its middle.
fn kept(offset: f32, room: f32, old: f32, new: f32) -> f32 {
    let beside = room / 2. - offset - old.max(room) / 2.;
    let beside = beside * new / old.max(1.);
    let long = new.max(room);
    (room / 2. - long / 2. - beside).clamp(room - long, 0.)
}

impl FileView {
    /// The picture that is on screen by itself, without a frame for cutting it.
    fn alone<'a>(&self, cx: &'a App) -> Option<&'a Arc<RenderImage>> {
        let (_, view) = self.picture.filter(|_| self.frame.is_none())?;
        match self.files.read(cx).picture(view)? {
            Picture::Here(picture) => Some(picture),
            Picture::Loading | Picture::Failed => None,
        }
    }

    fn room(&self) -> (f32, f32) {
        let room = self.zoom.scroll.bounds().size;
        (room.width.as_f32(), room.height.as_f32())
    }

    /// The scale that it has now, and its own size.
    fn scaled(&self, picture: &RenderImage) -> (f32, (f32, f32)) {
        let own = picture.size(0);
        let own = (own.width.0 as f32, own.height.0 as f32);
        let scale = self.zoom.scale.unwrap_or_else(|| fit(own, self.room()));
        (scale, own)
    }

    fn zoom_to(&mut self, to: Option<f32>, cx: &mut Context<Self>) {
        let Some((now, own)) = self.alone(cx).map(|picture| self.scaled(picture)) else {
            return;
        };
        let room = self.room();
        self.zoom.scale = to;
        let offset = self.zoom.scroll.offset();
        let to = to.unwrap_or(0.);
        let length = |own: f32, scale: f32| own * scale + 2. * EDGE;
        self.zoom.scroll.set_offset(point(
            px(kept(
                offset.x.as_f32(),
                room.0,
                length(own.0, now),
                length(own.0, to),
            )),
            px(kept(
                offset.y.as_f32(),
                room.1,
                length(own.1, now),
                length(own.1, to),
            )),
        ));
        cx.notify();
    }

    fn zoom_by(&mut self, larger: bool, cx: &mut Context<Self>) {
        let now = self.alone(cx).map(|picture| self.scaled(picture).0);
        if let Some(to) = now.and_then(|now| next(now, larger)) {
            self.zoom_to(Some(to), cx);
        }
    }

    /// Whether a key was for the picture: `+`, `-` and `0`, and the arrows once it is larger than the
    /// window.
    pub(super) fn zoom_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        // macOS reports the arrow keys with the function modifier, and `+` can need Shift.
        let modifiers = Modifiers {
            function: false,
            shift: false,
            ..stroke.modifiers
        };
        if modifiers != Modifiers::default() || self.alone(cx).is_none() {
            return false;
        }
        let moves = match stroke.key.as_str() {
            "+" | "=" => {
                self.zoom_by(true, cx);
                return true;
            }
            "-" => {
                self.zoom_by(false, cx);
                return true;
            }
            "0" => {
                self.zoom_to(None, cx);
                return true;
            }
            "left" => (STEP, 0.),
            "right" => (-STEP, 0.),
            "up" => (0., STEP),
            "down" => (0., -STEP),
            _ => return false,
        };
        if self.zoom.scale.is_none() {
            return false;
        }
        let (scroll, most) = (&self.zoom.scroll, self.zoom.scroll.max_offset());
        let mut offset = scroll.offset();
        offset.x = (offset.x + px(moves.0)).clamp(-most.x, px(0.));
        offset.y = (offset.y + px(moves.1)).clamp(-most.y, px(0.));
        scroll.set_offset(offset);
        cx.notify();
        true
    }

    pub(super) fn zoom_buttons(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        if self.alone(cx).is_none() {
            return vec![];
        }
        let step = |name: &str, words: &'static str, larger: bool| {
            // How large it is while it fits is only known once it was drawn.
            let now = self.zoom.scale;
            let there = now.is_none_or(|now| next(now, larger).is_some());
            self.button(name, words, there, cx, move |this, cx| {
                this.zoom_by(larger, cx)
            })
        };
        vec![
            step("smaller", "Smaller", false),
            step("larger", "Larger", true),
            self.button("fit", "Fit", self.zoom.scale.is_some(), cx, |this, cx| {
                this.zoom_to(None, cx);
            }),
        ]
    }

    /// The picture as large as somebody wants it.
    pub(super) fn zoomed(&self, picture: &Arc<RenderImage>, name: String) -> AnyElement {
        let drawn = img(picture.clone());
        let drawn = match self.zoom.scale {
            None => drawn.size_full().object_fit(ObjectFit::ScaleDown),
            Some(scale) => {
                let own = picture.size(0);
                let side = |own: i32| px(own as f32 * scale);
                drawn.flex_none().w(side(own.width.0)).h(side(own.height.0))
            }
        };
        let around = div().flex().items_center().justify_center().p(px(EDGE));
        // Smaller than the window, it stands in the middle.
        let around = match self.zoom.scale {
            None => around.size_full(),
            Some(_) => around.min_w_full().min_h_full().flex_none(),
        };
        div()
            .id(self.id("picture"))
            .debug_selector(|| "picture".into())
            .role(Role::Image)
            .aria_label(name)
            .size_full()
            .flex()
            // Otherwise it is only as high as the window, and its upper part is out of reach.
            .items_start()
            .overflow_scroll()
            .track_scroll(&self.zoom.scroll)
            .child(around.child(drawn.debug_selector(|| "picture-itself".into())))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, kept, next};

    #[test]
    fn a_picture_fits_and_a_small_one_stays_as_it_is() {
        assert_eq!(fit((2_000., 1_000.), (1_032., 832.)), 0.5);
        assert_eq!(fit((1_000., 4_000.), (1_032., 832.)), 0.2);
        assert_eq!(fit((30., 20.), (1_032., 832.)), 1.);
        // Nothing is known of the window before the first frame.
        assert!(fit((2_000., 1_000.), (0., 0.)) > 0.);
    }

    #[test]
    fn steps_go_on_from_what_fits() {
        assert_eq!((next(0.3, true), next(0.3, false)), (Some(0.5), Some(0.25)));
        assert_eq!(
            (next(0.5, true), next(0.5, false)),
            (Some(0.75), Some(0.25))
        );
        assert_eq!((next(8., true), next(0.05, false)), (None, None));
    }

    #[test]
    fn what_is_in_the_middle_stays_there() {
        // It fitted, and is four times as large now.
        assert_eq!(kept(0., 800., 800., 3_200.), -1_200.);
        // A quarter of the way down stays there.
        assert_eq!(kept(-400., 800., 3_200., 6_400.), -1_200.);
        // One that is narrower than the window stands in the middle before.
        assert_eq!(kept(0., 800., 200., 1_600.), -400.);
        // At an edge there is nothing beyond it, and a small one isn't scrolled.
        assert_eq!(kept(0., 800., 3_200., 1_600.), 0.);
        assert_eq!(kept(-900., 800., 3_200., 400.), 0.);
    }
}
