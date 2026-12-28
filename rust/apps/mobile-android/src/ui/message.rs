//! The views of one message: who wrote it, what it replies to, its words, and what others did
//! with it. A screen reader reads the row as a whole, and finds everything that a finger can
//! press in it in the menu of the message.

use aulora_screens::{
    chat::{Quote, Reaction, Said},
    services::Card,
};
use aulora_tokens::{Scheme, Size, space};
use aulora_ui_android::{Host, widgets::*};
use jni::{Env, errors::Result, sys::jint};

use super::row::{color, new_face, put_part};
use crate::android::*;

// The parts of a row, from the top.
pub const DAY: jint = 0;
pub const NEW: jint = 1;
const LINE: jint = 2;

// The line has the face and, beside it, the column with these.
const FACE: jint = 0;
const COLUMN: jint = 1;

pub const HEAD: jint = 0;
pub const QUOTE: jint = 1;
pub const BODY: jint = 2;
pub const PICTURE: jint = 3;
pub const FILES: jint = 4;
/// Films and sounds, with what plays them.
const PLAYERS: jint = 5;
const CARDS: jint = 6;
pub const REACTIONS: jint = 7;
pub const REPLIES: jint = 8;
pub const NOTES: jint = 9;
pub const STATE: jint = 10;

// Values of public constants in the Android SDK.
const GRAVITY_CENTER: jint = 0x11;
/// Neither the view nor anything in it.
const NO_HIDE_DESCENDANTS: jint = 4;

/// The numbers of what can be pressed in a row.
#[derive(Clone, Copy)]
pub struct Ids {
    pub row: jint,
    pub quote: jint,
    pub reaction: jint,
    pub replies: jint,
    pub card: jint,
}

pub fn build<'local>(
    env: &mut Env<'local>,
    host: &Host,
    number: jint,
    ids: Ids,
) -> Result<LinearLayout<'local>> {
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    let row = LinearLayout::new(env, context)?;
    row.set_orientation(env, VERTICAL)?;
    let view: &View = row.as_ref();
    full_width(env, view)?;
    style.pad(env, view, 4, 1)?;
    view.set_minimum_height(env, style.px(TARGET))?;
    view.set_id(env, ids.row)?;
    for ink in [palette.text_muted, palette.accent_text] {
        let text = style.text(env, context, Size::Ui, ink, &style.strong)?;
        hide(env, &text)?;
        add(env, &row, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }

    let line = LinearLayout::new(env, context)?;
    line.set_baseline_aligned(env, false)?;
    let face = new_face(env, host)?;
    put_part(env, &line, &face, WRAP_CONTENT, 0., style.px(space(3)))?;
    let column = LinearLayout::new(env, context)?;
    column.set_orientation(env, VERTICAL)?;
    add(env, &line, &column, 0, WRAP_CONTENT, 1.)?;
    add(env, &row, &line, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    // In the order of the numbers above.
    let head = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
    let quote = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
    quote.set_max_lines(env, 2)?;
    let end = TruncateAt::end(env)?;
    quote.set_ellipsize(env, &end)?;
    // Only the message itself has links.
    let body: TextView = MessageText::new(env, context)?.into();
    style.dress(env, &body, Size::Copy, palette.text, &style.body)?;
    body.set_link_text_color(env, argb(palette.accent_text))?;
    for text in [&head, &quote, &body] {
        hide(env, text)?;
        add(env, &column, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }

    let picture = ImageView::new(env, context)?;
    let view: &View = picture.as_ref();
    // The row says what it is.
    view.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
    // Until it has come, and if it can't.
    view.set_background_color(env, argb(palette.surface_1))?;
    add(env, &column, &picture, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    let files = style.text(env, context, Size::Ui, palette.text, &style.body)?;
    hide(env, &files)?;
    add(env, &column, &files, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    let players = LinearLayout::new(env, context)?;
    players.set_orientation(env, VERTICAL)?;
    add(env, &column, &players, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    let cards = LinearLayout::new(env, context)?;
    cards.set_orientation(env, VERTICAL)?;
    add(env, &column, &cards, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    let scroll = HorizontalScrollView::new(env, context)?;
    let view: &View = scroll.as_ref();
    view.set_important_for_accessibility(env, NO_HIDE_DESCENDANTS)?;
    view.set_focusable(env, false)?;
    view.set_horizontal_scroll_bar_enabled(env, false)?;
    let chips = LinearLayout::new(env, context)?;
    let layout = LayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT)?;
    let group: &ViewGroup = scroll.as_ref();
    let child: &View = chips.as_ref();
    group.add_view(env, child, &layout)?;
    add(env, &column, &scroll, WRAP_CONTENT, WRAP_CONTENT, 0.)?;

    let replies = style.text(env, context, Size::Ui, palette.accent_text, &style.strong)?;
    let notes = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
    let state = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
    for text in [&replies, &notes, &state] {
        hide(env, text)?;
        add(env, &column, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    for (text, id) in [(&quote, ids.quote), (&replies, ids.replies)] {
        make_pressable(env, host, number, text, id)?;
    }
    Ok(row)
}

/// For a finger. It takes no focus, because the row has the menu.
fn make_pressable(
    env: &mut Env,
    host: &Host,
    number: jint,
    text: &TextView,
    id: jint,
) -> Result<()> {
    text.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
    let view: &View = text.as_ref();
    view.set_id(env, id)?;
    let click = ButtonListener::new(env, host.id, number)?;
    view.set_on_click_listener(env, &click)?;
    view.set_focusable(env, false)
}

/// Whether a press on it does something. Otherwise it goes to the row.
fn allow_press(env: &mut Env, host: &Host, view: &View, allowed: bool) -> Result<()> {
    view.set_clickable(env, allowed)?;
    let height = if allowed { host.style.px(TARGET) } else { 0 };
    view.set_minimum_height(env, height)?;
    if allowed {
        let touch = host.style.row_feedback(env)?;
        view.set_foreground(env, &touch)
    } else {
        view.set_foreground(env, Drawable::null())
    }
}

/// The place of the face, and the column beside it.
pub fn parts<'local>(
    env: &mut Env<'local>,
    row: &ViewGroup,
) -> Result<(View<'local>, ViewGroup<'local>)> {
    let line = row.get_child_at(env, LINE)?;
    let line = env.cast_local::<ViewGroup>(line)?;
    let face = line.get_child_at(env, FACE)?;
    let column = line.get_child_at(env, COLUMN)?;
    Ok((face, env.cast_local::<ViewGroup>(column)?))
}

/// Without a face, the words stand where those of the message above do.
pub fn indent(env: &mut Env, host: &Host, column: &ViewGroup, has_face: bool) -> Result<()> {
    let style = &host.style;
    let start = if has_face {
        0
    } else {
        style.px(super::row::FACE_SIDE) + style.px(space(3))
    };
    let column: &View = column.as_ref();
    column.set_padding_relative(env, start, 0, 0, 0)
}

pub fn text_at<'local>(
    env: &mut Env<'local>,
    column: &ViewGroup,
    part: jint,
) -> Result<TextView<'local>> {
    let view = column.get_child_at(env, part)?;
    env.cast_local::<TextView>(view)
}

/// The name in the color of its role, what they are if they aren't a person, and the time.
pub fn show_head(
    env: &mut Env,
    host: &Host,
    column: &ViewGroup,
    said: Option<&Said>,
    time: Option<&str>,
) -> Result<()> {
    let view = text_at(env, column, HEAD)?;
    show_if(env, view.as_ref(), said.is_some())?;
    let Some(said) = said else { return Ok(()) };
    let palette = host.style.palette;
    let ink = said.ink.as_ref().and_then(|ink| match host.style.scheme {
        Scheme::Dark => ink.dark.as_deref(),
        Scheme::Light => ink.light.as_deref(),
    });
    let ink = ink.and_then(color).unwrap_or(palette.accent_text);
    let mut text = said.author.clone();
    let (from, to) = (0, units(&text));
    let mut marks = vec![
        Mark {
            from,
            to,
            look: Look::Strong,
        },
        Mark {
            from,
            to,
            look: Look::Colored(ink, None),
        },
    ];
    if let Some(label) = said.label {
        text += "  ";
        let from = units(&text);
        text += label;
        marks.push(Mark {
            from,
            to: units(&text),
            look: Look::Colored(palette.accent_text, Some(palette.accent_soft)),
        });
    }
    if let Some(time) = time {
        text += " · ";
        text += time;
    }
    set_rich_text(env, &host.style, &view, &text, &marks)
}

pub fn show_quote(
    env: &mut Env,
    host: &Host,
    column: &ViewGroup,
    quote: Option<&Quote>,
) -> Result<()> {
    let view = text_at(env, column, QUOTE)?;
    if let Some(quote) = quote {
        set_text(env, &view, &format!("↪ {}: {}", quote.author, quote.text))?;
    }
    show_if(env, view.as_ref(), quote.is_some())?;
    let goes = quote.is_some_and(|quote| quote.tap.is_some());
    allow_press(env, host, view.as_ref(), goes)
}

pub fn show_replies(
    env: &mut Env,
    host: &Host,
    column: &ViewGroup,
    words: Option<&str>,
) -> Result<()> {
    let view = text_at(env, column, REPLIES)?;
    if let Some(words) = words {
        set_text(env, &view, words)?;
    }
    show_if(env, view.as_ref(), words.is_some())?;
    allow_press(env, host, view.as_ref(), words.is_some())
}

/// The place for the players of this message, empty. Nothing if it has none.
pub fn players<'local>(
    env: &mut Env<'local>,
    column: &ViewGroup,
    wanted: bool,
) -> Result<Option<LinearLayout<'local>>> {
    let place = column.get_child_at(env, PLAYERS)?;
    let place = env.cast_local::<LinearLayout>(place)?;
    let all: &ViewGroup = place.as_ref();
    if all.get_child_count(env)? > 0 {
        // Those of the message that the row showed before.
        all.remove_all_views(env)?;
    }
    show_if(env, place.as_ref(), wanted)?;
    Ok(wanted.then_some(place))
}

/// What links to GitHub lead to, each on its own below the words.
pub fn show_cards(
    env: &mut Env,
    host: &Host,
    (number, id): (jint, jint),
    column: &ViewGroup,
    cards: &[Card],
) -> Result<()> {
    let place = column.get_child_at(env, CARDS)?;
    show_if(env, &place, !cards.is_empty())?;
    if cards.is_empty() {
        return Ok(());
    }
    let place = env.cast_local::<LinearLayout>(place)?;
    let all: &ViewGroup = place.as_ref();
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    for _ in all.get_child_count(env)?..cards.len() as jint {
        let card = style.text(env, context, Size::Ui, palette.text, &style.body)?;
        hide(env, &card)?;
        make_pressable(env, host, number, &card, id)?;
        let view: &View = card.as_ref();
        let shape = style.rounded(env, argb(palette.surface_1), Some((1., palette.control)))?;
        // The finger has more room than the eye sees.
        let shape = InsetDrawable::new(env, &shape, style.px(space(1)))?;
        view.set_background(env, &shape)?;
        // A new background takes the padding away.
        style.pad(env, view, 4, 3)?;
        view.set_minimum_height(env, style.px(TARGET))?;
        view.set_clickable(env, true)?;
        add(env, &place, &card, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    for at in 0..all.get_child_count(env)? {
        let view = all.get_child_at(env, at)?;
        let card = cards.get(at as usize);
        show_if(env, &view, card.is_some())?;
        if let Some(card) = card {
            put(env, all, at, &card_text(card))?;
        }
    }
    Ok(())
}

fn card_text(card: &Card) -> String {
    format!("{}\n{}", card.title, card.about)
}

/// The card that stands in the pressed view. Others can have come and gone since it was drawn.
pub fn pressed_card<'a>(text: &str, cards: &'a [Card]) -> Option<&'a Card> {
    cards.iter().find(|card| card_text(card) == text)
}

/// The emojis below a message, in one line that scrolls sideways.
pub fn show_reactions(
    env: &mut Env,
    host: &Host,
    (number, id): (jint, jint),
    column: &ViewGroup,
    reactions: &[Reaction],
) -> Result<()> {
    let scroll = column.get_child_at(env, REACTIONS)?;
    show_if(env, &scroll, !reactions.is_empty())?;
    if reactions.is_empty() {
        return Ok(());
    }
    let scroll = env.cast_local::<ViewGroup>(scroll)?;
    let line = scroll.get_child_at(env, 0)?;
    let line = env.cast_local::<LinearLayout>(line)?;
    let chips: &ViewGroup = line.as_ref();
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    for _ in chips.get_child_count(env)?..reactions.len() as jint {
        let chip = style.text(env, context, Size::Ui, palette.text, &style.strong)?;
        hide(env, &chip)?;
        make_pressable(env, host, number, &chip, id)?;
        chip.set_gravity(env, GRAVITY_CENTER)?;
        let view: &View = chip.as_ref();
        view.set_minimum_height(env, style.px(TARGET))?;
        view.set_minimum_width(env, style.px(TARGET))?;
        add(env, &line, &chip, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    }
    for at in 0..chips.get_child_count(env)? {
        let view = chips.get_child_at(env, at)?;
        let reaction = reactions.get(at as usize);
        show_if(env, &view, reaction.is_some())?;
        let Some(reaction) = reaction else { continue };
        put(env, chips, at, &chip_text(reaction))?;
        // A stronger border too, for whoever can't tell the colors apart.
        let (fill, border) = if reaction.mine {
            (palette.accent_soft, (2., palette.accent))
        } else {
            (palette.surface_1, (1., palette.control))
        };
        let shape = style.rounded(env, argb(fill), Some(border))?;
        shape.set_corner_radius(env, style.px(space(4)) as f32)?;
        // The finger has more room than the eye sees.
        let shape = InsetDrawable::new(env, &shape, style.px(space(1)))?;
        view.set_background(env, &shape)?;
        // A new background takes the padding away.
        style.pad(env, &view, 4, 0)?;
        view.set_clickable(env, reaction.tap.is_some())?;
    }
    Ok(())
}

fn chip_text(reaction: &Reaction) -> String {
    format!("{} {}", reaction.emoji, reaction.count)
}

/// The reaction whose emoji stands in the pressed view. Others can have come and gone since it
/// was drawn, and then its place is another one's.
pub fn pressed<'a>(text: &str, reactions: &'a [Reaction]) -> Option<&'a Reaction> {
    reactions.iter().find(|reaction| {
        let count = text.strip_prefix(reaction.emoji.as_str());
        count.is_some_and(|count| count.starts_with(' '))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaction(emoji: &str, count: u32) -> Reaction {
        Reaction {
            emoji: emoji.into(),
            count,
            mine: false,
            spoken: String::new(),
            tap: None,
        }
    }

    #[test]
    fn a_press_finds_its_emoji_after_others_have_changed() {
        let drawn = reaction("👍🏽", 2);
        let now = [reaction("🚀", 1), reaction("👍", 5), reaction("👍🏽", 3)];
        let found = pressed(&chip_text(&drawn), &now);
        assert_eq!(found, Some(&now[2]));
        // The last one has taken it back.
        assert_eq!(pressed(&chip_text(&reaction("🌲", 1)), &now), None);
    }
}
