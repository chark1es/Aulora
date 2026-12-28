//! The trial's screens as GPUI views. Roles, names and tab stops are the ones
//! that the desktop gives AccessKit.
mod input;
#[cfg(target_family = "wasm")]
mod web;

use aulora_tokens::{DIRECTORY_WIDTH, Palette};
use aulora_web_trial::{DOCUMENT, SECTIONS, Screen, Trial, channels, section};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FollowMode, FontWeight, KeyBinding,
    ListAlignment, ListState, Role, ScrollHandle, SharedString, Stateful, Window, actions, div,
    list, prelude::*, px, rgb,
};
use input::TextInput;

actions!(trial, [Next, Previous, Enter]);

/// Below this width the channel list goes above the conversation.
const NARROW: f32 = 704.;

pub struct View {
    trial: Trial,
    colors: &'static Palette,
    email: Entity<TextInput>,
    password: Entity<TextInput>,
    composer: Entity<TextInput>,
    channels: Vec<FocusHandle>,
    list: ListState,
    page: ScrollHandle,
}

impl View {
    pub fn new(trial: Trial, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let colors = trial.scheme.palette();
        let composer = format!("Message {}", trial.title());
        let list = ListState::new(trial.messages.len(), ListAlignment::Bottom, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        let view = Self {
            colors,
            email: TextInput::new("Email", false, colors, cx),
            password: TextInput::new("Password", true, colors, cx),
            composer: TextInput::new(composer, false, colors, cx),
            channels: channels()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            list,
            page: ScrollHandle::new(),
            trial,
        };
        let first = match view.trial.screen {
            Screen::SignIn => &view.email,
            _ => &view.composer,
        };
        let first = first.read(cx).focus_handle.clone();
        window.focus(&first, cx);
        view
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        match self.trial.screen {
            Screen::SignIn => {
                let email = self.email.read(cx).content.clone();
                let password = self.password.read(cx).content.clone();
                if self.trial.sign_in(&email, &password) {
                    let next = self.composer.read(cx).focus_handle.clone();
                    window.focus(&next, cx);
                }
            }
            Screen::Chat => {
                let opened = self.channels.iter().position(|c| c.is_focused(window));
                if let Some(channel) = opened {
                    self.trial.open(channel);
                } else {
                    self.send(window, cx);
                }
            }
            Screen::Document => {}
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (draft, composing) = {
            let composer = self.composer.read(cx);
            (composer.content.clone(), composer.marked_range.is_some())
        };
        if !composing && self.trial.send(&draft) {
            let end = self.list.item_count();
            self.list.splice(end..end, 1);
            self.list.scroll_to_end();
            self.composer
                .update(cx, |input, cx| input.reset(window, cx));
        }
        cx.notify();
    }

    fn button(&self, id: &'static str, label: &'static str) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .px_4()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(self.colors.accent.0))
            .text_color(rgb(self.colors.on_accent.0))
            .focus(|x| x.border_2().border_color(rgb(self.colors.text.0)))
            .child(label)
    }

    fn sign_in(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("sign-in")
                    .role(Role::Form)
                    .aria_label("Sign in to Aulora")
                    .w(px(384.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_6()
                    .bg(rgb(c.chat.0))
                    .child(heading("sign-in-title", 1, "Sign in to Aulora").text_size(px(20.)))
                    .child(self.email.clone())
                    .child(self.password.clone())
                    .children(self.trial.problem.map(|problem| {
                        div()
                            .id("problem")
                            .role(Role::Alert)
                            .aria_label(problem)
                            .text_color(rgb(c.danger.0))
                            .child(problem)
                    }))
                    .child(
                        self.button("submit", "Sign in")
                            .on_click(cx.listener(|this, _, w, cx| this.enter(&Enter, w, cx))),
                    ),
            )
            .into_any_element()
    }

    fn directory(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        div()
            .id("channels")
            .role(Role::Navigation)
            .aria_label("Channels")
            .overflow_y_scroll()
            .p_2()
            .bg(rgb(c.surface_1.0))
            .children(channels().enumerate().map(|(i, name)| {
                let current = self.trial.channel == i;
                div()
                    .id(("channel", i))
                    .role(Role::Link)
                    .aria_label(name)
                    .aria_selected(current)
                    .track_focus(&self.channels[i])
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(rgb(if current { c.text.0 } else { c.text_muted.0 }))
                    .when(current, |x| x.bg(rgb(c.surface_3.0)))
                    .focus(|x| x.border_2().border_color(rgb(c.focus.0)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trial.open(i);
                        cx.notify();
                    }))
                    .child(name)
            }))
    }

    fn chat(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let view = cx.entity();
        let total = self.trial.messages.len();
        let timeline = list(self.list.clone(), move |i, _, cx| {
            let message = view.read(cx).trial.messages[i].clone();
            div()
                .id(("message", i))
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!(
                    "{}, {}: {}",
                    message.author, message.time, message.body
                )))
                .aria_position_in_set(i + 1)
                .aria_size_of_set(total)
                .w_full()
                .px_4()
                .py_3()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(message.author),
                        )
                        .child(div().text_color(rgb(c.text_muted.0)).child(message.time)),
                )
                .child(div().child(SharedString::from(message.body)))
                .into_any()
        });
        div()
            .size_full()
            .flex()
            .when(narrow, |x| x.flex_col())
            .child(if narrow {
                div()
                    .h(px(180.))
                    .flex()
                    .flex_col()
                    .child(self.directory(cx))
            } else {
                div()
                    .w(px(DIRECTORY_WIDTH))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.directory(cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .bg(rgb(c.chat.0))
                    .child(
                        heading("title", 1, self.trial.title())
                            .px_4()
                            .py_2()
                            .text_size(px(18.)),
                    )
                    .child(
                        div()
                            .id("messages")
                            .role(Role::List)
                            .aria_label("Messages")
                            .flex_1()
                            .min_h_0()
                            .child(timeline.size_full()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .p_3()
                            .child(div().flex_1().min_w_0().child(self.composer.clone()))
                            .child(
                                self.button("send", "Send")
                                    .on_click(cx.listener(|this, _, w, cx| this.send(w, cx))),
                            ),
                    )
                    .child(
                        div()
                            .id("status")
                            .role(Role::Status)
                            .aria_label(SharedString::from(self.trial.announcement.clone())),
                    ),
            )
            .into_any_element()
    }

    fn document(&self) -> AnyElement {
        let c = self.colors;
        div()
            .id("document")
            .role(Role::Document)
            .aria_label(DOCUMENT)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.page)
            .bg(rgb(c.backdrop.0))
            .p_4()
            .child(
                div()
                    .w_full()
                    .max_w(px(736.))
                    .mx_auto()
                    .p_8()
                    .bg(rgb(c.paper.0))
                    .text_color(rgb(c.ink.0))
                    .child(heading("document-title", 1, DOCUMENT).text_size(px(36.)))
                    .children((0..SECTIONS).map(|i| {
                        let (title, body) = section(i);
                        div()
                            .mt_8()
                            .child(heading(("section", i), 2, title).text_size(px(20.)))
                            .children(body.map(|text| div().mt_3().child(text)))
                    })),
            )
            .into_any_element()
    }
}

fn heading(
    id: impl Into<gpui::ElementId>,
    level: usize,
    text: impl Into<SharedString>,
) -> Stateful<gpui::Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(text.clone())
        .font_family(aulora_tokens::DISPLAY)
        .child(text)
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(NARROW);
        #[cfg(target_family = "wasm")]
        web::publish(self, cx);
        let screen = match self.trial.screen {
            Screen::SignIn => self.sign_in(cx),
            Screen::Chat => self.chat(narrow, cx),
            Screen::Document => self.document(),
        };
        div()
            .size_full()
            .font_family(aulora_tokens::BODY)
            .text_size(px(15.))
            .line_height(px(22.))
            .bg(rgb(self.colors.bg.0))
            .text_color(rgb(self.colors.text.0))
            .on_action(cx.listener(|_, _: &Next, w, cx| w.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, w, cx| w.focus_prev(cx)))
            .on_action(cx.listener(Self::enter))
            .child(screen)
    }
}

pub fn bind(cx: &mut App) {
    input::bind(cx);
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Previous, None),
        KeyBinding::new("enter", Enter, None),
    ]);
}
