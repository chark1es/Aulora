//! Turning a picture and keeping a part of it, on screen. What that means for the file is
//! decided in `aulora_client_edit::picture`.

use std::{cell::Cell, rc::Rc, sync::Arc};

use aulora_api::documents::{Content, Picture as About};
use aulora_client_edit::picture::{Area, EARLIER, Framing, LOSSY};
use aulora_local_files::picture::turned;
use gpui::{
    BorderStyle, Bounds, Corners, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    RenderImage, canvas, fill, outline, point, size as sized,
};

use super::*;
use crate::model::let_go;

const HOW: &str = "Drag over the part to keep. Or use the arrow keys to move the frame, and Shift with them to change \
                   its size.";
const NEWER: &str =
    "Somebody has saved another version meanwhile. If you save, you decide what becomes of both.";

/// A picture that somebody turns or cuts.
pub(super) struct Frame {
    /// The version that they see. Another one doesn't take its place meanwhile.
    revision: i64,
    framing: Framing,
    lossy: bool,
    /// The picture, and by how many quarter turns.
    drawn: Option<(u8, Arc<RenderImage>)>,
    /// Where the pointer went down, from 0 to 1 of the picture.
    from: Option<(f32, f32)>,
    /// Where the picture is in the window.
    place: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
}

impl Frame {
    /// What was drawn only for this. A picture that isn't turned is that of the file.
    fn own(&mut self) -> Option<Picture> {
        let (turns, drawn) = self.drawn.take()?;
        (turns != 0).then_some(Picture::Here(drawn))
    }

    pub(super) fn is_changed(&self) -> bool {
        self.framing.edits().is_some()
    }
}

/// The largest place in the middle for something of this size, and no larger than it is.
fn fitted(within: Bounds<Pixels>, (wide, high): (f32, f32)) -> Bounds<Pixels> {
    let (most_wide, most_high) = (within.size.width.as_f32(), within.size.height.as_f32());
    let scale = (most_wide / wide).min(most_high / high).clamp(0., 1.);
    let (wide, high) = (px(wide * scale), px(high * scale));
    let left = within.origin.x + (within.size.width - wide) / 2.;
    let top = within.origin.y + (within.size.height - high) / 2.;
    Bounds {
        origin: point(left, top),
        size: sized(wide, high),
    }
}

/// A point of the window, from 0 to 1 of the picture.
fn part_of(at: Point<Pixels>, place: Bounds<Pixels>) -> (f32, f32) {
    let part = |at: Pixels, from: Pixels, all: Pixels| (at - from).as_f32() / all.as_f32().max(1.);
    (
        part(at.x, place.origin.x, place.size.width),
        part(at.y, place.origin.y, place.size.height),
    )
}

/// The frame inside of the picture's place.
fn inside(place: Bounds<Pixels>, area: Area, (wide, high): (u32, u32)) -> Bounds<Pixels> {
    let part = |own: u32, all: u32| own as f32 / all.max(1) as f32;
    Bounds {
        origin: point(
            place.origin.x + place.size.width * part(area.left, wide),
            place.origin.y + place.size.height * part(area.top, high),
        ),
        size: sized(
            place.size.width * part(area.width, wide),
            place.size.height * part(area.height, high),
        ),
    }
}

impl FileView {
    /// Whether this picture can be turned here.
    pub(super) fn can_frame(&self, sheet: &Sheet, online: bool) -> bool {
        let shown = sheet.shown();
        shown.is_some_and(|it| it.edit && it.viewer == Viewer::Picture)
            && online
            && self.looking.is_none()
            && self.frame.is_none()
            && sheet.saving() == State::Saved
    }

    /// Its size comes from the server, since what is on screen can be smaller.
    pub(super) fn begin_frame(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self
            .sheet(cx)
            .and_then(Sheet::file)
            .map(|file| file.revision)
        else {
            return;
        };
        self.framing = Some(revision);
        self.said = Some(("Loading…".into(), false));
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.read_version(&id, revision, now));
        self.follow_frame(cx);
        cx.notify();
    }

    /// Begins once the size is here, and says why if it isn't coming.
    pub(super) fn follow_frame(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self.framing else { return };
        let Some(sheet) = self.sheet(cx) else { return };
        if let Some(why) = sheet.problem(revision) {
            self.said = Some((why.to_owned().into(), true));
            self.framing = None;
            return;
        }
        let Some(Content::Picture(about)) = sheet.content_of(revision) else {
            return;
        };
        let About {
            width,
            height,
            lossy,
        } = *about;
        (self.framing, self.said) = (None, None);
        let Some(framing) = Framing::new((width, height)) else {
            return;
        };
        let focus = cx.focus_handle().tab_stop(true);
        self.next = Some(focus.clone());
        self.frame = Some(Frame {
            revision,
            framing,
            lossy,
            drawn: None,
            from: None,
            place: Rc::default(),
            focus,
        });
        self.draw_turned(cx);
    }

    /// Turns the picture on screen, away from the interface's thread.
    fn draw_turned(&mut self, cx: &mut Context<Self>) {
        let picture = self
            .picture
            .and_then(|(_, view)| self.files.read(cx).picture(view));
        let (Some(Picture::Here(picture)), Some(frame)) = (picture.cloned(), &self.frame) else {
            return;
        };
        let turns = frame.framing.turns();
        let made = cx
            .background_executor()
            .spawn(async move { turned(&picture, turns) });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                let made = made.map(|made| (turns, made));
                let gone = match &mut this.frame {
                    Some(frame) if frame.framing.turns() == turns => {
                        let gone = frame.own();
                        frame.drawn = made;
                        gone
                    }
                    // Nothing has drawn it yet, so nothing keeps it.
                    _ => None,
                };
                let_go(gone, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn reframe(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Framing)) {
        let Some(frame) = &mut self.frame else { return };
        let before = frame.framing.turns();
        act(&mut frame.framing);
        if frame.framing.turns() != before {
            self.draw_turned(cx);
        }
        cx.notify();
    }

    /// One version of everything. If somebody else has saved meanwhile, the server says so, and
    /// this person decides.
    fn save_frame(&mut self, cx: &mut Context<Self>) {
        let Some(mut frame) = self.frame.take() else {
            return;
        };
        self.next = Some(self.focus.clone());
        cx.notify();
        let Some(edits) = frame.framing.edits() else {
            let_go(frame.own(), cx);
            self.said = Some(("The picture is as it was.".into(), false));
            return;
        };
        let (id, seen) = (self.id.clone(), frame.revision);
        let result = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.edit_seen(&id, seen, edits, now))
        });
        if let Some(Err(why)) = result {
            // Nothing of it is lost.
            self.said = Some((why.into(), true));
            self.next = Some(frame.focus.clone());
            self.frame = Some(frame);
        } else {
            let_go(frame.own(), cx);
        }
    }

    pub(super) fn forget_frame(&mut self, cx: &mut App) {
        self.framing = None;
        let gone = self.frame.take().and_then(|mut frame| frame.own());
        let_go(gone, cx);
    }

    pub(super) fn drop_frame(&mut self, cx: &mut Context<Self>) {
        self.forget_frame(cx);
        self.next = Some(self.focus.clone());
        // A newer picture can have come meanwhile.
        self.follow(cx);
        cx.notify();
    }

    fn frame_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let (right, down) = match stroke.key.as_str() {
            "left" => (-1, 0),
            "right" => (1, 0),
            "up" => (0, -1),
            "down" => (0, 1),
            "escape" if stroke.modifiers == Modifiers::default() => {
                self.drop_frame(cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if stroke.modifiers == shift {
            self.reframe(cx, |framing| framing.stretch(right, down));
        } else if stroke.modifiers == Modifiers::default() {
            self.reframe(cx, |framing| framing.shift(right, down));
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn frame_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(frame) = &mut self.frame {
            frame.from = Some(part_of(event.position, frame.place.get()));
            cx.notify();
        }
    }

    fn frame_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = &mut self.frame else { return };
        // It can have been let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            frame.from = None;
            return;
        }
        if let Some(from) = frame.from {
            let to = part_of(event.position, frame.place.get());
            frame.framing.keep_between(from, to);
            cx.notify();
        }
    }

    pub(super) fn drawn_frame(
        &self,
        frame: &Frame,
        sheet: &Sheet,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let (framing, place) = (frame.framing, frame.place.clone());
        let drawn = frame.drawn.clone();
        let (line, shade) = (kit::color(colors.focus), kit::color(colors.chat));
        let picture = canvas(
            move |bounds, _, _| {
                let (_, drawn) = drawn?;
                let size = drawn.size(0);
                let of = (size.width.0 as f32, size.height.0 as f32);
                let shown = fitted(bounds, of);
                place.set(shown);
                Some((drawn, shown))
            },
            move |bounds, ready, w, _| {
                let Some((drawn, shown)) = ready else { return };
                let _ = w.paint_image(bounds, shown, Corners::default(), drawn, 0, false);
                let kept = inside(shown, framing.part(), framing.size());
                // What goes is still there to be seen, but paler.
                let (end, last) = (shown.bottom_right(), kept.bottom_right());
                let pale = |from: Point<Pixels>, to: Point<Pixels>| {
                    let size = sized(to.x - from.x, to.y - from.y);
                    let color = gpui::Hsla::from(shade).opacity(0.7);
                    fill(Bounds { origin: from, size }, color)
                };
                for (from, to) in [
                    (shown.origin, point(end.x, kept.origin.y)),
                    (point(shown.origin.x, last.y), end),
                    (
                        point(shown.origin.x, kept.origin.y),
                        point(kept.origin.x, last.y),
                    ),
                    (point(last.x, kept.origin.y), point(end.x, last.y)),
                ] {
                    w.paint_quad(pale(from, to));
                }
                w.paint_quad(outline(kept, line, BorderStyle::Solid));
            },
        )
        .size_full();
        let words = framing.words();
        let is_behind = sheet
            .file()
            .is_some_and(|file| file.revision != frame.revision);
        let changed = frame.is_changed();
        let notes = [Some(EARLIER), frame.lossy.then_some(LOSSY)];
        let id = self.id("frame");
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_4()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_none()
                    .gap_2()
                    .child(
                        self.press("turn-left", "Turn left", true, cx, |this, _, cx| {
                            this.reframe(cx, Framing::turn_left);
                        }),
                    )
                    .child(
                        self.press("turn-right", "Turn right", true, cx, |this, _, cx| {
                            this.reframe(cx, Framing::turn_right);
                        }),
                    )
                    .child(self.press(
                        "uncut",
                        "Keep all of it",
                        framing.is_cut(),
                        cx,
                        |this, _, cx| {
                            this.reframe(cx, Framing::uncut);
                        },
                    ))
                    .child(
                        self.press("frame-save", "Save picture", changed, cx, |this, _, cx| {
                            this.save_frame(cx);
                        }),
                    )
                    .child(
                        self.press("frame-cancel", "Cancel", true, cx, |this, _, cx| {
                            this.drop_frame(cx);
                        }),
                    ),
            )
            .children(is_behind.then(|| kit::status(colors, self.id("frame-newer"), NEWER, true)))
            .child(kit::note(colors, self.id("frame-how"), HOW))
            .children(
                notes.into_iter().flatten().enumerate().map(|(at, words)| {
                    kit::note(colors, self.id(&format!("frame-note.{at}")), words)
                }),
            )
            .child(kit::status(
                colors,
                self.id("frame-words"),
                words.clone(),
                false,
            ))
            .child(
                div()
                    .id(id.clone())
                    .accessibility_id(id)
                    .role(Role::Group)
                    .aria_label(format!("Picture {}. {words}", self.name(cx)))
                    .track_focus(&frame.focus)
                    .flex_1()
                    .min_h_0()
                    .on_key_down(cx.listener(Self::frame_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::frame_down))
                    .on_mouse_move(cx.listener(Self::frame_move))
                    .child(picture),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(left: f32, top: f32, wide: f32, high: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(left), px(top)),
            size: sized(px(wide), px(high)),
        }
    }

    #[test]
    fn a_picture_lies_in_the_middle_and_the_pointer_finds_its_parts() {
        let place = fitted(at(10., 20., 400., 200.), (800., 800.));
        assert_eq!(place, at(110., 20., 200., 200.));
        // A small one isn't made larger.
        let small = fitted(at(0., 0., 400., 200.), (100., 50.));
        assert_eq!(small, at(150., 75., 100., 50.));
        assert_eq!(part_of(point(px(160.), px(120.)), place), (0.25, 0.5));
        let part = Area {
            left: 200,
            top: 400,
            width: 400,
            height: 400,
        };
        assert_eq!(inside(place, part, (800, 800)), at(160., 120., 100., 100.));
    }
}
