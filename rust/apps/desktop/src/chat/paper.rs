//! A PDF from a message, in place of the conversation.
use super::{lane::files::saving, viewer::Closed};
use crate::people::{People, Saving};
use aulora_api::{Id, files::PageSource};
use aulora_client_files::words::{clean, size};
use aulora_conversation::About;
use aulora_feature::HostAccount as _;
use aulora_pdf_view::PdfView;
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Role, SharedString,
    Subscription, Window, div, prelude::*,
};

const GONE: &str = "This file isn’t there any more.";

impl EventEmitter<Closed> for Paper {}

pub struct Paper {
    people: Entity<People>,
    host: Host,
    number: u64,
    file: Id,
    /// Nothing once nobody may see it any more.
    view: Option<Entity<PdfView>>,
    focus: FocusHandle,
    _follows: Subscription,
}

pub fn is_pdf(mime: Option<&str>) -> bool {
    mime == Some("application/pdf")
}

impl Paper {
    /// `name` is what the file is called.
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        file: Id,
        name: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let follows = cx.observe(&people, |this, people, cx| {
            // The access to it can end while someone reads.
            if matches!(people.read(cx).file(this.number, &this.file), About::Gone) {
                this.view = None;
            }
            cx.notify();
        });
        let view = host.account(cx).map(|access| {
            let of = PageSource::Attachment {
                attachment: file.clone(),
            };
            let (host, id) = (host.clone(), file.to_string());
            cx.new(|cx| PdfView::new(host, access, of, id, name, cx))
        });
        Self {
            people,
            host,
            number,
            file,
            view,
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            cx.emit(Closed);
            cx.stop_propagation();
        }
    }

    /// Mod+F. False if there is nothing to look in.
    pub fn find(&self, w: &mut Window, cx: &mut App) -> bool {
        let Some(view) = &self.view else { return false };
        view.update(cx, |view, cx| view.find(w, cx));
        true
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("paper.{name}"))
    }
}

impl Focusable for Paper {
    /// The pages have the keyboard, so that the arrow keys move them.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let view = self.view.as_ref();
        view.map_or_else(|| self.focus.clone(), |view| view.focus_handle(cx))
    }
}

impl Render for Paper {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let people = self.people.read(cx);
        let about = match people.file(self.number, &self.file) {
            About::Here(about) => Some(about),
            About::Unknown | About::Gone => None,
        };
        let name = clean(about.and_then(|it| it.name.as_deref()).unwrap_or_default());
        let detail = about.map(|about| {
            kit::note(colors, self.id("size"), size(about.size))
                .w_auto()
                .flex_none()
        });
        let how = people.saving(self.number, &self.file);
        let can_save = about.is_some() && !matches!(how, Some(Saving::Going { .. }));
        let how = how.map(|how| {
            let (words, problem) = saving(how);
            kit::status(colors, self.id("saving"), words, problem).w_auto()
        });
        let button = |id: &str, words: &'static str, enabled: bool| {
            kit::button(colors, self.id(id), words, Kind::Other, enabled)
        };
        let save = button("save", "Save", can_save)
            .aria_label(format!("Save {name}"))
            .when(can_save, |x| {
                x.on_click(cx.listener(|this, _, _, cx| {
                    let (number, file) = (this.number, this.file.clone());
                    this.people
                        .update(cx, |people, cx| people.save_as(number, &file, cx));
                }))
            });
        let close = button("close", "Close", true)
            .aria_label("Close the PDF")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Closed)));
        let body = match &self.view {
            Some(view) => view.clone().into_any_element(),
            None => kit::status(colors, self.id("gone"), GONE, true)
                .m_6()
                .into_any_element(),
        };
        div()
            .id(self.id("paper"))
            .when(self.view.is_none(), |x| x.track_focus(&self.focus))
            .role(Role::Group)
            .aria_label(format!("PDF {name}"))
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
                    .children(how)
                    .child(save)
                    .child(close),
            )
            .child(div().flex_1().min_h_0().w_full().child(body))
    }
}
