//! The text of a message, with its marks drawn. `aulora-client-chat` says what they mean.
use aulora_account::Lists;
use aulora_api::chat::Message;
use aulora_client_chat::{
    Names,
    markup::{self, Block, Span},
};
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit};
use gpui::{
    AnyElement, FontStyle, FontWeight, HighlightStyle, InteractiveText, SharedString, StyledText,
    UnderlineStyle, div, prelude::*, px,
};
use std::ops::Range;

pub struct Shown {
    pub drawn: AnyElement,
    /// The same without marks, for screen readers.
    pub plain: String,
}

pub fn plain(text: &str, names: &Names) -> String {
    markup::plain(&markup::parse(text, names))
}

/// The words of a message outside of its conversation. `lists` are those of the account.
pub fn words(message: &Message, lists: Option<&Lists>) -> String {
    if message.deleted_at.is_some() {
        return "This message was deleted.".into();
    }
    let Some(body) = &message.body else {
        return "The server can’t open this message any more.".into();
    };
    let people = message.mentions.users.iter();
    let people = people.filter_map(|user| Some((user.clone(), lists?.called(user).to_owned())));
    let names = Names {
        people: people.collect(),
        ..Names::default()
    };
    plain(body, &names)
}

/// A paragraph as one text, with what differs in it.
#[derive(Default)]
struct Line {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
}

impl Line {
    fn of(spans: &[Span], colors: &Palette) -> Self {
        let mut line = Self::default();
        line.add(spans, HighlightStyle::default(), colors);
        line
    }

    fn push(&mut self, text: &str, style: HighlightStyle) -> Range<usize> {
        let start = self.text.len();
        self.text.push_str(text);
        let range = start..self.text.len();
        if style != HighlightStyle::default() && !range.is_empty() {
            self.styles.push((range.clone(), style));
        }
        range
    }

    fn add(&mut self, spans: &[Span], style: HighlightStyle, colors: &Palette) {
        for span in spans {
            match span {
                Span::Text(text) => {
                    self.push(text, style);
                }
                Span::Code(text) => {
                    let background_color = Some(kit::color(colors.surface_2).into());
                    self.push(
                        text,
                        HighlightStyle {
                            background_color,
                            ..style
                        },
                    );
                }
                Span::Bold(inner) => {
                    let font_weight = Some(FontWeight::BOLD);
                    let style = HighlightStyle {
                        font_weight,
                        ..style
                    };
                    self.add(inner, style, colors);
                }
                Span::Italic(inner) => {
                    let font_style = Some(FontStyle::Italic);
                    let style = HighlightStyle {
                        font_style,
                        ..style
                    };
                    self.add(inner, style, colors);
                }
                Span::Link(address) => {
                    let underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        ..UnderlineStyle::default()
                    });
                    let range = self.push(address, HighlightStyle { underline, ..style });
                    self.links.push((range, address.clone()));
                }
                Span::Name { text, .. } => {
                    let style = HighlightStyle {
                        color: Some(kit::color(colors.accent_text).into()),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..style
                    };
                    self.push(text, style);
                }
            }
        }
    }
}

/// `id` names the message's text on this screen.
pub fn show(
    id: SharedString,
    text: &str,
    names: &Names,
    colors: &'static Palette,
    host: &Host,
) -> Shown {
    let blocks = markup::parse(text, names);
    let plain = markup::plain(&blocks);
    let drawn = blocks.iter().enumerate().map(|(at, block)| match block {
        Block::Code { text, .. } => div()
            .w_full()
            .my_1()
            .p_3()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
            .child(SharedString::from(text.clone()))
            .into_any_element(),
        Block::Paragraph(spans) => {
            let Line {
                text,
                styles,
                links,
            } = Line::of(spans, colors);
            let styled = StyledText::new(text).with_highlights(styles);
            if links.is_empty() {
                return styled.into_any_element();
            }
            let (ranges, addresses): (Vec<_>, Vec<_>) = links.into_iter().unzip();
            let host = host.clone();
            InteractiveText::new(SharedString::from(format!("{id}.{at}")), styled)
                .on_click(ranges, move |link, _, cx| {
                    host.open_external(&addresses[link], cx)
                })
                .into_any_element()
        }
    });
    Shown {
        drawn: div()
            .flex()
            .flex_col()
            .children(drawn.collect::<Vec<_>>())
            .into_any_element(),
        plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_become_styles_on_the_words_between_them() {
        let blocks = markup::parse(
            "see **this** *now* at https://example.org/a",
            &Names::default(),
        );
        let [Block::Paragraph(spans)] = &blocks[..] else {
            panic!("one paragraph: {blocks:?}")
        };
        let line = Line::of(spans, &aulora_tokens::DARK);
        assert_eq!(line.text, "see this now at https://example.org/a");
        let word = |range: &Range<usize>| line.text[range.clone()].to_owned();
        let bold = line
            .styles
            .iter()
            .filter(|(_, it)| it.font_weight.is_some());
        let bold: String = bold.map(|(range, _)| word(range)).collect();
        assert_eq!(bold, "this");
        let italic = line.styles.iter().filter(|(_, it)| it.font_style.is_some());
        let italic: Vec<_> = italic.map(|(range, _)| word(range)).collect();
        assert_eq!(italic, ["now"]);
        let [(range, address)] = &line.links[..] else {
            panic!("one link: {:?}", line.links)
        };
        assert_eq!(
            (word(range).as_str(), address.as_str()),
            ("https://example.org/a", "https://example.org/a")
        );
    }
}
