//! Markdown on the desktop. See the README.

mod line;

use std::rc::Rc;

use aulora_client_chat::{
    document::Tick,
    markup::Span,
    rows::{Row, plain_rows, rows, words},
};
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit};
use gpui::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveText, KeyDownEvent, ListAlignment,
    ListOffset, ListState, Pixels, Role, SharedString, StyledText, Toggled, Window, div, list,
    prelude::*, px,
};

pub use self::line::Line;

/// What to do when someone ticks a box, or clears it.
pub type OnTick = Rc<dyn Fn(Tick, &mut Window, &mut App)>;

type Colors = &'static Palette;

/// One document in one place on screen. Keep it for as long as that is there.
pub struct Prose {
    id: SharedString,
    label: SharedString,
    text: SharedString,
    rows: Rc<Vec<Row>>,
    list: ListState,
    focus: FocusHandle,
}

impl Prose {
    /// `id` comes from [`Host::control_id`], and `label` says what it is.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, cx: &mut App) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            text: SharedString::default(),
            rows: Rc::default(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Shows this text. What is in view stays there as well as it can.
    pub fn set(&mut self, text: &str) {
        if self.text == text && !text.is_empty() {
            return;
        }
        self.text = SharedString::from(text.to_owned());
        self.take(rows(text));
    }

    /// Shows these texts as they are, each under its name. Nothing in them is Markdown.
    pub fn set_texts<'a>(&mut self, texts: impl IntoIterator<Item = (&'a str, &'a str)>) {
        self.text = SharedString::default();
        self.take(plain_rows(texts));
    }

    fn take(&mut self, rows: Vec<Row>) {
        let same = |(a, b): &(&Row, &Row)| a == b;
        let head = self.rows.iter().zip(&rows).take_while(same).count();
        let left = self.rows[head..]
            .iter()
            .rev()
            .zip(rows[head..].iter().rev());
        let tail = left.take_while(same).count();
        self.list
            .splice(head..self.rows.len() - tail, rows.len() - tail - head);
        self.rows = Rc::new(rows);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The addresses in it, each once and in their order.
    pub fn links(&self, colors: Colors) -> Vec<String> {
        let mut all: Vec<String> = vec![];
        for row in &*self.rows {
            let (Row::Heading(_, spans)
            | Row::Paragraph(spans, _)
            | Row::Quote(spans)
            | Row::Item { text: spans, .. }) = row
            else {
                continue;
            };
            for (_, address) in Line::of(spans, colors).links {
                if !all.contains(&address) {
                    all.push(address);
                }
            }
        }
        all
    }

    /// Whether the key was for scrolling.
    fn scroll(list: &ListState, key: &str) -> bool {
        let line = kit::space(10);
        let page = list.viewport_bounds().size.height - line;
        match key {
            "up" => list.scroll_by(-line),
            "down" => list.scroll_by(line),
            "pageup" => list.scroll_by(-page),
            "pagedown" | "space" => list.scroll_by(page),
            "home" => list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: Pixels::ZERO,
            }),
            "end" => list.scroll_to_end(),
            _ => return false,
        }
        true
    }

    /// Without `on_tick`, nobody can tick a box here.
    pub fn show(&self, host: &Host, on_tick: Option<OnTick>, cx: &App) -> impl IntoElement + use<> {
        let colors = host.colors(cx);
        let (rows, id, host) = (self.rows.clone(), self.id.clone(), host.clone());
        let drawn = list(self.list.clone(), move |at, _, _| {
            let id = SharedString::from(format!("{id}.{at}"));
            match rows.get(at) {
                Some(row) => show(row, id, colors, &host, on_tick.as_ref()),
                None => div().into_any_element(),
            }
        });
        let list = self.list.clone();
        div()
            .id(self.id.clone())
            .accessibility_id(self.id.clone())
            .role(Role::Document)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .focus_visible(|x| x.border_color(kit::color(colors.focus)))
            .border_1()
            .border_color(gpui::transparent_black())
            .size_full()
            .on_key_down(move |event: &KeyDownEvent, w, cx| {
                let stroke = &event.keystroke;
                if !stroke.modifiers.modified() && Self::scroll(&list, &stroke.key) {
                    w.refresh();
                    cx.stop_propagation();
                }
            })
            .child(drawn.size_full())
    }
}

/// The words with their marks, and links that open with the mouse.
fn styled(id: &SharedString, spans: &[Span], colors: Colors, host: &Host) -> AnyElement {
    let line = Line::of(spans, colors);
    let styled = StyledText::new(line.text).with_highlights(line.styles);
    if line.links.is_empty() {
        return styled.into_any_element();
    }
    let (ranges, addresses): (Vec<_>, Vec<_>) = line.links.into_iter().unzip();
    let host = host.clone();
    // Mouse only: whoever shows a document has buttons for its links, see [`Prose::links`].
    InteractiveText::new(SharedString::from(format!("{id}.words")), styled)
        .on_click(ranges, move |link, _, cx| {
            host.open_external(&addresses[link], cx);
        })
        .into_any_element()
}

fn show(
    row: &Row,
    id: SharedString,
    colors: Colors,
    host: &Host,
    on_tick: Option<&OnTick>,
) -> AnyElement {
    let named = |role: Role, label: String| {
        div()
            .id(id.clone())
            .accessibility_id(id.clone())
            .role(role)
            .aria_label(label)
            .w_full()
            .px_6()
    };
    match row {
        Row::Heading(level, spans) => {
            let size = match level {
                1 => 7,
                2 => 6,
                3 => 5,
                _ => 4,
            };
            named(Role::Heading, words(spans))
                .aria_level(usize::from(*level))
                .pt_4()
                .pb_2()
                .font_weight(FontWeight::BOLD)
                .text_size(kit::space(size))
                .line_height(kit::space(size + 2))
                .child(styled(&id, spans, colors, host))
                .into_any_element()
        }
        Row::Paragraph(spans, first) => named(Role::Paragraph, words(spans))
            .when(*first, |x| x.pt_2())
            .child(styled(&id, spans, colors, host))
            .into_any_element(),
        Row::Code(text, first, last) => named(Role::Code, text.to_string())
            .when(*first, |x| x.pt_2())
            .child(
                div()
                    .w_full()
                    .px_3()
                    .when(*first, |x| x.pt_2().rounded_t(kit::space(1)))
                    .when(*last, |x| x.pb_2().rounded_b(kit::space(1)))
                    .bg(kit::color(colors.surface_2))
                    .child(text.clone()),
            )
            .into_any_element(),
        Row::Item {
            number,
            text,
            depth,
            tick,
        } => {
            let plain = words(text);
            let mark = match (tick, number) {
                (Some(tick), _) => box_of(&id, &plain, *tick, colors, on_tick),
                (None, Some(number)) => div().child(format!("{number}.")).into_any_element(),
                (None, None) => div().child("•").into_any_element(),
            };
            // Its number is only drawn, and nobody would hear it.
            let spoken = match (tick, number) {
                (None, Some(number)) => format!("{number}. {plain}"),
                _ => plain,
            };
            named(Role::ListItem, spoken)
                .pt_1()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .pl(kit::space(u16::from(*depth) * 6))
                        .child(div().flex_none().min_w(kit::space(4)).child(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(styled(&id, text, colors, host)),
                        ),
                )
                .into_any_element()
        }
        Row::Quote(spans) => named(Role::Blockquote, words(spans))
            .pt_2()
            .child(
                div()
                    .pl_3()
                    .border_l_2()
                    .border_color(kit::color(colors.control))
                    .text_color(kit::color(colors.text_muted))
                    .child(styled(&id, spans, colors, host)),
            )
            .into_any_element(),
        Row::Divider => div()
            .px_6()
            .py_3()
            .child(div().h(px(1.)).w_full().bg(kit::color(colors.border)))
            .into_any_element(),
    }
}

fn box_of(
    id: &SharedString,
    words: &str,
    tick: Tick,
    colors: Colors,
    on_tick: Option<&OnTick>,
) -> AnyElement {
    let done = if tick.done { "✓" } else { "" };
    let toggled = if tick.done {
        Toggled::True
    } else {
        Toggled::False
    };
    let look = kit::frame(colors, format!("{id}.box"), words.to_owned())
        .role(Role::CheckBox)
        .aria_toggled(toggled)
        .size(kit::space(4))
        .mt(px(2.))
        .border_color(kit::color(colors.control))
        .text_size(kit::small())
        .child(done);
    let Some(on_tick) = on_tick.cloned() else {
        return look.cursor_default().into_any_element();
    };
    look.on_click(move |_, w, cx| on_tick(tick, w, cx))
        .into_any_element()
}
