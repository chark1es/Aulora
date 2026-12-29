//! The text of a message, with its marks drawn. `aulora-client-chat` says what they mean.
use aulora_account::Lists;
use aulora_api::chat::Message;
use aulora_client_chat::{
    Names,
    markup::{self, Block},
};
use aulora_conversation::named;
use aulora_prose::Line;
use aulora_tokens::Palette;
use aulora_ui_gpui::{features::Host, kit};
use gpui::{AnyElement, InteractiveText, SharedString, StyledText, div, prelude::*};

pub struct Shown {
    pub drawn: AnyElement,
    /// The same without marks, for screen readers.
    pub plain: String,
}

pub fn plain(text: &str, names: &Names) -> String {
    markup::plain(&markup::parse(text, names))
}

/// The links in a text, for whoever doesn't use a mouse.
pub fn links(text: &str) -> Vec<String> {
    markup::links(&markup::parse(text, &Names::default()))
}

/// The words of a message outside of its conversation. `lists` are those of the account.
pub fn words(message: &Message, lists: Option<&Lists>) -> String {
    if message.deleted_at.is_some() {
        return "This message was deleted.".into();
    }
    let Some(body) = &message.body else {
        return "The server can’t open this message any more.".into();
    };
    let names = lists.map(|lists| named(lists, &message.mentions));
    plain(body, &names.unwrap_or_default())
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
            // Mouse only: a link has no focus of its own, so each is among the buttons of its message.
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
    use std::ops::Range;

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
