//! A picture in full size, in place of the conversation. With more than one in a message, the
//! arrow keys lead from one to the next.
use super::lane::files::saving;
use crate::people::{People, Picture, Saving};
use aulora_api::Id;
use aulora_client_files::words::{clean, size};
use aulora_conversation::About;
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, ObjectFit, RenderImage, Role, SharedString, Subscription, Window, div, img,
    prelude::*, px,
};
use std::sync::Arc;

const NOT_SHOWN: &str = "This picture can’t be shown. You can still save it.";

/// Someone is done looking.
pub struct Closed;
impl EventEmitter<Closed> for Viewer {}

pub struct Viewer {
    people: Entity<People>,
    host: Host,
    number: u64,
    /// The pictures of one message.
    files: Vec<Id>,
    at: usize,
    /// One point of the picture for each of the screen. Otherwise all of it is in view.
    actual: bool,
    focus: FocusHandle,
    _follows: [Subscription; 2],
}

/// Where a step leads. It ends at the first and the last one.
fn step(at: usize, count: usize, on: bool) -> usize {
    if on {
        (at + 1).min(count.saturating_sub(1))
    } else {
        at.saturating_sub(1)
    }
}

impl Viewer {
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        files: Vec<Id>,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let follows = [
            cx.observe(&people, |_, _, cx| cx.notify()),
            cx.on_release(|this, cx| this.leave(cx)),
        ];
        let this = Self {
            people,
            host,
            number,
            at: at.min(files.len().saturating_sub(1)),
            files,
            actual: false,
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        };
        this.enter(cx);
        this
    }

    fn enter(&self, cx: &mut App) {
        if let Some(file) = self.files.get(self.at) {
            let number = self.number;
            self.people
                .update(cx, |people, cx| people.open_large(number, file, cx));
        }
    }

    fn leave(&self, cx: &mut App) {
        if let Some(file) = self.files.get(self.at) {
            let number = self.number;
            self.people
                .update(cx, |people, cx| people.close_large(number, file, cx));
        }
    }

    fn go(&mut self, on: bool, cx: &mut Context<Self>) {
        let next = step(self.at, self.files.len(), on);
        if next != self.at {
            self.leave(cx);
            self.at = next;
            self.actual = false;
            self.enter(cx);
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        if modifiers != Modifiers::default() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(Closed),
            "left" => self.go(false, cx),
            "right" => self.go(true, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("viewer.{name}"))
    }

    fn drawn(&self, picture: &Arc<RenderImage>, name: &str, w: &Window) -> AnyElement {
        let picture_id = self.id("picture");
        let frame = div()
            .id(picture_id)
            .role(Role::Image)
            .aria_label(format!("Picture {name}"));
        if !self.actual {
            let picture = img(picture.clone())
                .size_full()
                .object_fit(ObjectFit::ScaleDown);
            return frame.size_full().child(picture).into_any_element();
        }
        let size = picture.size(0);
        let points = |pixels: gpui::DevicePixels| px(pixels.0 as f32 / w.scale_factor());
        let picture = img(picture.clone())
            .flex_none()
            .w(points(size.width))
            .h(points(size.height));
        frame
            .size_full()
            .overflow_scroll()
            .child(picture)
            .into_any_element()
    }
}

impl Focusable for Viewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let number = self.number;
        let people = self.people.read(cx);
        let file = self.files.get(self.at);
        let about = match file.map(|file| people.file(number, file)) {
            Some(About::Here(about)) => Some(about),
            // The access to it can end while someone looks.
            Some(About::Unknown | About::Gone) | None => None,
        };
        let name = clean(about.and_then(|it| it.name.as_deref()).unwrap_or_default());
        let here = file.and_then(|file| people.large(number, file));
        let is_here = matches!(here, Some(Picture::Here(_)));
        let shown = match here.filter(|_| about.is_some()) {
            Some(Picture::Here(picture)) => self.drawn(picture, &name, w),
            Some(Picture::Loading) => {
                kit::status(colors, self.id("status"), "Loading…", false).into_any_element()
            }
            Some(Picture::Failed) | None => {
                kit::status(colors, self.id("status"), NOT_SHOWN, true).into_any_element()
            }
        };
        let how = file.and_then(|file| people.saving(number, file));
        let busy = matches!(how, Some(Saving::Going { .. }));
        let how = how.map(|how| {
            let (words, problem) = saving(how);
            kit::status(colors, self.id("saving"), words, problem)
        });
        let count = self.files.len();
        let place = (count > 1).then(|| format!("{} of {count}", self.at + 1));
        let place = place.map(|words| kit::status(colors, self.id("place"), words, false));
        let detail =
            about.map(|about| kit::note(colors, self.id("size"), size(about.size)).flex_none());
        let button = |id: &str, words: &'static str, enabled: bool| {
            kit::button(colors, self.id(id), words, Kind::Other, enabled)
        };
        let arrow = |id: &str, words: &'static str, on: bool| {
            let enabled = step(self.at, count, on) != self.at;
            button(id, words, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.go(on, cx)))
            })
        };
        let ways = (count > 1).then(|| {
            [
                arrow("before", "Previous", false),
                arrow("next", "Next", true),
            ]
        });
        let scale = if self.actual { "Fit" } else { "Actual size" };
        let scale = is_here.then(|| {
            button("scale", scale, true).on_click(cx.listener(|this, _, _, cx| {
                this.actual = !this.actual;
                cx.notify();
            }))
        });
        let can_save = about.is_some() && !busy;
        let save = button("save", "Save", can_save)
            .aria_label(format!("Save {name}"))
            .when(can_save, |x| {
                x.on_click(cx.listener(|this, _, _, cx| {
                    if let Some(file) = this.files.get(this.at) {
                        let number = this.number;
                        this.people
                            .update(cx, |people, cx| people.save_as(number, file, cx));
                    }
                }))
            });
        let close = button("close", "Close", true)
            .aria_label("Close the picture")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed)));
        div()
            .id(self.id("viewer"))
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label(format!("Picture {name}"))
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.bg))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_6()
                    .py_3()
                    .border_b_1()
                    .border_color(kit::color(colors.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(kit::title(self.id("title"), name)),
                    )
                    .children(detail)
                    .children(place)
                    .children(how)
                    .children(ways.into_iter().flatten())
                    .children(scale)
                    .child(save)
                    .child(close),
            )
            .child(div().flex_1().min_h_0().w_full().p_4().child(shown))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_stop_at_both_ends() {
        assert_eq!((step(0, 3, true), step(2, 3, true)), (1, 2));
        assert_eq!((step(1, 3, false), step(0, 3, false)), (0, 0));
        assert_eq!((step(0, 1, true), step(0, 0, true)), (0, 0));
    }
}
