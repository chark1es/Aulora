//! Markdown on the desktop. See the README.

mod line;

use std::rc::Rc;

use aulora_client_chat::{
    document::{Piece, Tick, parse},
    markup::{Block, Span, plain},
};
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit};
use gpui::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveText, KeyDownEvent, ListAlignment,
    ListOffset, ListState, Pixels, Role, SharedString, StyledText, Toggled, Window, div, list,
    prelude::*, px,
};

pub use self::line::Line;

/// A paragraph or a piece of code that is longer than this many bytes is drawn in parts, so
/// that only those in view take time.
const LONG: usize = 2_000;

/// What to do when someone ticks a box, or clears it.
pub type OnTick = Rc<dyn Fn(Tick, &mut Window, &mut App)>;

type Colors = &'static Palette;

/// What stands in one row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Heading(u8, Vec<Span>),
    /// False if it goes on from the row before.
    Paragraph(Vec<Span>, bool),
    /// Whether it begins and ends the code.
    Code(SharedString, bool, bool),
    Item {
        /// Its number in a list that has them.
        number: Option<usize>,
        text: Vec<Span>,
        depth: u8,
        tick: Option<Tick>,
    },
    Quote(Vec<Span>),
    Divider,
}

fn words(spans: &[Span]) -> String {
    plain(&[Block::Paragraph(spans.to_vec())])
}

/// Parts of a long paragraph, broken where it has a line break of its own.
fn parts(spans: Vec<Span>) -> Vec<Vec<Span>> {
    let mut parts = vec![];
    let mut part: Vec<Span> = vec![];
    let mut long = 0;
    for span in spans {
        let Span::Text(text) = &span else {
            long += words(std::slice::from_ref(&span)).len();
            part.push(span);
            continue;
        };
        let mut rest = text.as_str();
        while long + rest.len() > LONG {
            let from = LONG.saturating_sub(long);
            let from = rest.ceil_char_boundary(from);
            let Some(at) = rest[from..].find('\n') else {
                break;
            };
            let (own, next) = (&rest[..from + at], &rest[from + at + 1..]);
            part.push(Span::Text(own.into()));
            parts.push(std::mem::take(&mut part));
            (long, rest) = (0, next);
        }
        if !rest.is_empty() {
            long += rest.len();
            part.push(Span::Text(rest.into()));
        }
    }
    if !part.is_empty() || parts.is_empty() {
        parts.push(part);
    }
    parts
}

fn code(text: &str) -> Vec<Row> {
    let mut parts = vec![String::new()];
    for line in text.split('\n') {
        if parts.last().is_some_and(|part| part.len() > LONG) {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            if !part.is_empty() {
                part.push('\n');
            }
            // An empty line needs its height.
            part.push_str(if line.is_empty() { " " } else { line });
        }
    }
    let last = parts.len() - 1;
    let parts = parts.into_iter().enumerate();
    parts
        .map(|(at, part)| Row::Code(part.into(), at == 0, at == last))
        .collect()
}

fn rows(text: &str) -> Vec<Row> {
    let mut rows = vec![];
    for piece in parse(text) {
        match piece {
            Piece::Heading { level, text } => rows.push(Row::Heading(level, text)),
            Piece::Paragraph(spans) => {
                let parts = parts(spans).into_iter().enumerate();
                rows.extend(parts.map(|(at, part)| Row::Paragraph(part, at == 0)));
            }
            Piece::Code { text, .. } => rows.extend(code(&text)),
            Piece::List { ordered, items } => {
                // One number for each depth. A deeper list begins again.
                let mut numbers: Vec<usize> = vec![];
                for item in items {
                    let depth = usize::from(item.depth);
                    numbers.resize(depth + 1, 0);
                    numbers[depth] += 1;
                    rows.push(Row::Item {
                        number: ordered.then(|| numbers[depth]),
                        text: item.text,
                        depth: item.depth,
                        tick: item.tick,
                    });
                }
            }
            Piece::Quote(spans) => rows.push(Row::Quote(spans)),
            Piece::Divider => rows.push(Row::Divider),
        }
    }
    rows
}

/// Texts without any Markdown, each under its name.
fn plain_rows<'a>(texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Row> {
    let rows = texts.into_iter().flat_map(|(name, text)| {
        let name = Row::Heading(4, vec![Span::Text(name.into())]);
        std::iter::once(name).chain(code(text))
    });
    rows.collect()
}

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
                Some(row) => row.show(id, colors, &host, on_tick.as_ref()),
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
    InteractiveText::new(SharedString::from(format!("{id}.words")), styled)
        .on_click(ranges, move |link, _, cx| {
            host.open_external(&addresses[link], cx);
        })
        .into_any_element()
}

impl Row {
    fn show(
        &self,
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
        match self {
            Self::Heading(level, spans) => {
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
            Self::Paragraph(spans, first) => named(Role::Paragraph, words(spans))
                .when(*first, |x| x.pt_2())
                .child(styled(&id, spans, colors, host))
                .into_any_element(),
            Self::Code(text, first, last) => named(Role::Code, text.to_string())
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
            Self::Item {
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
            Self::Quote(spans) => named(Role::Blockquote, words(spans))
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
            Self::Divider => div()
                .px_6()
                .py_3()
                .child(div().h(px(1.)).w_full().bg(kit::color(colors.border)))
                .into_any_element(),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Vec<Span> {
        vec![Span::Text(text.into())]
    }

    #[test]
    fn a_plain_text_keeps_what_looks_like_markdown() {
        let own = "# One\n```\n  * two\n```\n\nthree";
        assert_eq!(
            plain_rows([("LICENSE", own), ("NOTICE", "four")]),
            [
                Row::Heading(4, text("LICENSE")),
                Row::Code("# One\n```\n  * two\n```\n \nthree".into(), true, true),
                Row::Heading(4, text("NOTICE")),
                Row::Code("four".into(), true, true),
            ]
        );
    }

    #[test]
    fn a_document_becomes_rows() {
        let found = rows("# Trip\n\nBring maps.\n\n1. one\n2. two\n\n- [x] rope\n\n---\n\n> soon");
        let item = |number, words: &str, tick| Row::Item {
            number,
            text: text(words),
            depth: 0,
            tick,
        };
        let Some(Row::Item {
            tick: Some(tick), ..
        }) = found.get(4)
        else {
            panic!("a box: {found:?}");
        };
        assert!(tick.done);
        let wanted = [
            Row::Heading(1, text("Trip")),
            Row::Paragraph(text("Bring maps."), true),
            item(Some(1), "one", None),
            item(Some(2), "two", None),
            item(None, "rope", Some(*tick)),
            Row::Divider,
            Row::Quote(text("soon")),
        ];
        assert_eq!(found, wanted);
    }

    #[test]
    fn long_texts_are_drawn_in_parts_and_lose_nothing() {
        let line = "a line of a long text, with é in it";
        let long = [line; 1000].join("\n");
        let found = rows(&long);
        assert!(found.len() > 10);
        let whole = found.iter().map(|row| match row {
            Row::Paragraph(spans, _) => words(spans),
            other => panic!("{other:?}"),
        });
        let whole: Vec<String> = whole.collect();
        assert!(whole.iter().all(|part| part.len() < LONG + line.len() + 2));
        // Without marks, a break is a blank.
        assert_eq!(whole.join(" "), long.replace('\n', " "));
        let found = rows(&format!("```\n{long}\n```"));
        assert!(found.len() > 10);
        assert!(matches!(found[0], Row::Code(_, true, false)));
        assert!(matches!(found[found.len() - 1], Row::Code(_, false, true)));
    }
}
