//! Text in which parts look different.

use super::*;

/// A part of a text, counted as Android counts it.
#[derive(Clone, Copy, Debug)]
pub struct Mark<'a> {
    pub from: jint,
    pub to: jint,
    pub look: Look<'a>,
}

#[derive(Clone, Copy, Debug)]
pub enum Look<'a> {
    Strong,
    Slanted,
    Code,
    /// `MessageText` opens it in the browser.
    Link(&'a str),
    /// With this color, on this one if there is any.
    Colored(Color, Option<Color>),
}

/// Sets a text with its marks. Of two at the same place, the later one is drawn over the
/// first.
pub fn set_rich_text(
    env: &mut Env,
    style: &Style,
    view: &TextView,
    text: &str,
    marks: &[Mark<'_>],
) -> Result<()> {
    if marks.is_empty() {
        return set_text(env, view, text);
    }
    let plain = env.new_string(text)?;
    let rich = SpannableString::new(env, &plain)?;
    for mark in marks {
        let (from, to) = (mark.from, mark.to);
        // A value of `Spanned`: text that is added at either end doesn't get it.
        const EXCLUSIVE: jint = 0x21;
        if from >= to {
            continue;
        }
        match mark.look {
            Look::Strong => {
                let font = TypefaceSpan::new(env, &style.strong)?;
                rich.set_span(env, &font, from, to, EXCLUSIVE)?;
            }
            Look::Slanted => {
                // A value of `Typeface`.
                const ITALIC: jint = 2;
                let slanted = StyleSpan::new(env, ITALIC)?;
                rich.set_span(env, &slanted, from, to, EXCLUSIVE)?;
            }
            Look::Code => {
                let family = env.new_string("monospace")?;
                let font = TypefaceSpan::of_family(env, &family)?;
                rich.set_span(env, &font, from, to, EXCLUSIVE)?;
                let behind = BackgroundColorSpan::new(env, argb(style.palette.surface_1))?;
                rich.set_span(env, &behind, from, to, EXCLUSIVE)?;
            }
            Look::Link(address) => {
                let address = env.new_string(address)?;
                let link = UrlSpan::new(env, &address)?;
                rich.set_span(env, &link, from, to, EXCLUSIVE)?;
            }
            Look::Colored(color, behind) => {
                let color = ForegroundColorSpan::new(env, argb(color))?;
                rich.set_span(env, &color, from, to, EXCLUSIVE)?;
                if let Some(behind) = behind {
                    let behind = BackgroundColorSpan::new(env, argb(behind))?;
                    rich.set_span(env, &behind, from, to, EXCLUSIVE)?;
                }
            }
        }
    }
    let rich = env.cast_local::<JCharSequence>(rich)?;
    view.set_text(env, &rich)
}
