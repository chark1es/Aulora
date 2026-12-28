//! Ember Loam tokens as UIKit colors, and text that follows Dynamic Type.
use std::ptr::NonNull;

use aulora_tokens::{Color, Palette, Scheme};
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::{NSInteger, NSString};
use objc2_ui_kit::{
    UIColor, UIContentSizeCategoryAdjusting, UIFont, UIFontTextStyle, UILabel,
    UIListContentTextProperties, UINavigationBar, UINavigationBarAppearance, UITraitCollection,
    UIUserInterfaceStyle,
};

/// Picks one color role, such as `|p| p.text`.
pub type Role = fn(&Palette) -> Color;

/// A color that follows the system appearance. UIKit asks again whenever the
/// appearance changes, so views never need restyling. Don't store its CGColor,
/// which stays fixed.
pub fn color(role: Role) -> Retained<UIColor> {
    let provider = RcBlock::new(move |traits: NonNull<UITraitCollection>| {
        // SAFETY: UIKit passes a valid trait collection for the whole call.
        let style = unsafe { traits.as_ref().userInterfaceStyle() };
        let scheme = if style == UIUserInterfaceStyle::Dark {
            Scheme::Dark
        } else {
            Scheme::Light
        };
        let color = Retained::autorelease_ptr(fixed(role(scheme.palette())));
        NonNull::new(color).expect("a retained color is never null")
    });
    // SAFETY: the provider returns a valid, autoreleased color, and captures
    // only a function pointer, so any thread may call it.
    unsafe { UIColor::colorWithDynamicProvider(&provider) }
}

fn fixed(Color(rgb): Color) -> Retained<UIColor> {
    let channel = |shift: u32| f64::from((rgb >> shift) & 255) / 255.;
    UIColor::colorWithRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.)
}

/// The Ember Loam bar, over content that scrolls and at its end.
pub fn paint(bar: &UINavigationBar, mtm: MainThreadMarker) {
    let appearance = UINavigationBarAppearance::new(mtm);
    appearance.configureWithOpaqueBackground();
    appearance.setBackgroundColor(Some(&color(|p| p.rail)));
    bar.setStandardAppearance(&appearance);
    bar.setCompactAppearance(Some(&appearance));
    bar.setScrollEdgeAppearance(Some(&appearance));
}

/// Styles one piece of text in a list. It wraps to at most `lines`. Use 0, for
/// no limit, unless the full text is a tap away.
pub fn text(
    properties: &UIListContentTextProperties,
    style: &UIFontTextStyle,
    lines: NSInteger,
    ink: Role,
) {
    properties.setFont(&UIFont::preferredFontForTextStyle(style));
    properties.setAdjustsFontForContentSizeCategory(true);
    properties.setNumberOfLines(lines);
    properties.setColor(&color(ink));
}

/// A label with the same styling as [`text`].
pub fn label(
    words: &NSString,
    style: &UIFontTextStyle,
    lines: NSInteger,
    ink: Role,
    mtm: MainThreadMarker,
) -> Retained<UILabel> {
    let label = UILabel::new(mtm);
    label.setText(Some(words));
    // SAFETY: both properties accept any font and color.
    unsafe {
        label.setFont(Some(&UIFont::preferredFontForTextStyle(style)));
        label.setTextColor(Some(&color(ink)));
    }
    label.setAdjustsFontForContentSizeCategory(true);
    label.setNumberOfLines(lines);
    label
}

pub fn string(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}
