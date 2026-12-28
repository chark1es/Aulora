//! Ember Loam tokens as UIKit colors, and text that follows Dynamic Type.
use std::ffi::c_void;
use std::ptr::NonNull;

use aulora_tokens::{Color, Palette, Scheme};
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::CGAffineTransform;
use objc2_foundation::{
    NSAttributedStringKey, NSDictionary, NSInteger, NSMutableDictionary, NSString, ns_string,
};
use objc2_ui_kit::{
    NSFontAttributeName, NSStringDrawing, UIButtonConfiguration, UIColor,
    UIContentSizeCategoryAdjusting, UIContentSizeCategoryLarge, UIFont, UIFontMetrics,
    UIFontTextStyle, UIFontTextStyleHeadline, UILabel, UIListContentTextProperties,
    UINavigationBar, UINavigationBarAppearance, UITraitCollection, UIUserInterfaceStyle,
};

/// Picks one color role, such as `|p| p.text`.
pub type Role = fn(&Palette) -> Color;

/// A color that follows the system appearance. UIKit asks again whenever the
/// appearance changes, so views never need restyling. Don't store its CGColor,
/// which stays fixed.
pub fn color(role: Role) -> Retained<UIColor> {
    following(move |scheme| role(scheme.palette()))
}

fn following(pick: impl Fn(Scheme) -> Color + Send + Sync + 'static) -> Retained<UIColor> {
    let provider = RcBlock::new(move |traits: NonNull<UITraitCollection>| {
        // SAFETY: UIKit passes a valid trait collection for the whole call.
        let style = unsafe { traits.as_ref().userInterfaceStyle() };
        let scheme = if style == UIUserInterfaceStyle::Dark {
            Scheme::Dark
        } else {
            Scheme::Light
        };
        let color = Retained::autorelease_ptr(fixed(pick(scheme)));
        NonNull::new(color).expect("a retained color is never null")
    });
    // SAFETY: the provider returns a valid, autoreleased color, and captures
    // only what may be shared, so any thread may call it.
    unsafe { UIColor::colorWithDynamicProvider(&provider) }
}

/// A color that is the same in light and in dark, such as one that a person chose.
pub fn fixed(Color(rgb): Color) -> Retained<UIColor> {
    let channel = |shift: u32| f64::from((rgb >> shift) & 255) / 255.;
    UIColor::colorWithRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.)
}

/// One color for light and one for dark, each `#rrggbb`. `otherwise` is for one that is missing.
pub fn either(light: Option<&str>, dark: Option<&str>, otherwise: Role) -> Retained<UIColor> {
    let (light, dark) = (light.and_then(parse), dark.and_then(parse));
    following(move |scheme| {
        let own = if scheme == Scheme::Dark { dark } else { light };
        own.unwrap_or_else(|| otherwise(scheme.palette()))
    })
}

fn parse(color: &str) -> Option<Color> {
    let digits = color.strip_prefix('#').filter(|own| own.len() == 6)?;
    u32::from_str_radix(digits, 16).ok().map(Color)
}

/// The same from `#rrggbb`.
pub fn hex(color: &str) -> Option<Retained<UIColor>> {
    parse(color).map(fixed)
}

/// The app's font for a text style. It grows with the person's text size, as the system's own
/// would. The app has the files, and Info.plist names them.
pub fn font(style: &UIFontTextStyle) -> Retained<UIFont> {
    // SAFETY: a constant on every iOS.
    let headline = unsafe { UIFontTextStyleHeadline };
    if style == headline {
        strong(style)
    } else {
        scaled(ns_string!("DMSans-Regular"), style)
    }
}

/// The same for words that stand out.
pub fn strong(style: &UIFontTextStyle) -> Retained<UIFont> {
    scaled(ns_string!("DMSans-SemiBold"), style)
}

/// The same for words that are set apart. The app has no slanted font of its own, so it slants
/// this one.
pub fn slanted(style: &UIFontTextStyle, is_strong: bool) -> Retained<UIFont> {
    let name = if is_strong {
        ns_string!("DMSans-SemiBold")
    } else {
        ns_string!("DMSans-Regular")
    };
    made(name, style, |font| {
        let slant = CGAffineTransform {
            a: 1.,
            b: 0.,
            c: 0.2,
            d: 1.,
            tx: 0.,
            ty: 0.,
        };
        // SAFETY: both take nothing.
        let (font, size) = unsafe { (font.fontDescriptor(), font.pointSize()) };
        UIFont::fontWithDescriptor_size(&font.fontDescriptorWithMatrix(slant), size)
    })
}

/// The same for code. Every iPhone has this font.
pub fn code(style: &UIFontTextStyle) -> Retained<UIFont> {
    scaled(ns_string!("Menlo-Regular"), style)
}

fn scaled(name: &NSString, style: &UIFontTextStyle) -> Retained<UIFont> {
    made(name, style, |font| font)
}

/// Changes the font before it learns to grow with the text size.
fn made(
    name: &NSString,
    style: &UIFontTextStyle,
    change: impl FnOnce(Retained<UIFont>) -> Retained<UIFont>,
) -> Retained<UIFont> {
    // The size that the metrics expect is the one at the standard text size.
    // SAFETY: a constant on every iOS.
    let large = unsafe { UIContentSizeCategoryLarge };
    let standard = UITraitCollection::traitCollectionWithPreferredContentSizeCategory(large);
    let system =
        UIFont::preferredFontForTextStyle_compatibleWithTraitCollection(style, Some(&standard));
    // SAFETY: takes nothing.
    let size = unsafe { system.pointSize() };
    match UIFont::fontWithName_size(name, size) {
        Some(font) => UIFontMetrics::metricsForTextStyle(style).scaledFontForFont(&change(font)),
        // Without the files. Text in another font is better than none.
        None => UIFont::preferredFontForTextStyle(style),
    }
}

// The way from a character to its picture. `UIFont` is a `CTFont` too.
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C-unwind" {
    fn CTFontGetGlyphsForCharacters(
        font: NonNull<c_void>,
        characters: NonNull<u16>,
        glyphs: NonNull<u16>,
        count: isize,
    ) -> bool;
}

/// Whether this phone has one picture for all of this emoji. Without one, it shows an empty box,
/// or the parts next to each other.
pub fn draws_emoji(emoji: &str) -> bool {
    let Some(font) = UIFont::fontWithName_size(ns_string!("AppleColorEmoji"), 32.) else {
        return true;
    };
    let has = |c: char| {
        // Joiners and tags have no picture of their own.
        if matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{e0020}'..='\u{e007f}') {
            return true;
        }
        let mut units = [0; 2];
        let count = c.encode_utf16(&mut units).len() as isize;
        let mut glyphs = [0_u16; 2];
        // SAFETY: both have place for as many as `count` says.
        unsafe {
            CTFontGetGlyphsForCharacters(
                NonNull::from(&*font).cast(),
                NonNull::from(&mut units).cast(),
                NonNull::from(&mut glyphs).cast(),
                count,
            )
        }
    };
    let width = |text: &str| {
        let ink: &AnyObject = &font;
        // SAFETY: a constant on every iOS, with the kind of value that it expects.
        unsafe {
            let look = NSDictionary::from_slices(&[NSFontAttributeName], &[ink]);
            string(text).sizeWithAttributes(Some(&look)).width
        }
    };
    emoji.chars().all(has) && (width(emoji) - width("😀")).abs() < 1.
}

/// What text looks like, by the names of the attributes.
type Attributes = NSDictionary<NSAttributedStringKey, AnyObject>;

/// Gives a button's title the app's font. UIKit asks again for each text size.
pub fn letter(look: &UIButtonConfiguration) {
    let letter = RcBlock::new(|old: NonNull<Attributes>| {
        // SAFETY: valid attributes for the whole call.
        let new = NSMutableDictionary::dictionaryWithDictionary(unsafe { old.as_ref() });
        // SAFETY: constants on every iOS.
        let (key, headline) = unsafe { (NSFontAttributeName, UIFontTextStyleHeadline) };
        new.insert(key, &font(headline));
        let new = Retained::autorelease_ptr(Retained::into_super(new));
        NonNull::new(new).expect("a retained dictionary is never null")
    });
    // SAFETY: a valid block, which UIKit copies. It returns autoreleased attributes.
    unsafe { look.setTitleTextAttributesTransformer(RcBlock::as_ptr(&letter)) };
}

/// The Ember Loam bar, over content that scrolls and at its end.
pub fn paint(bar: &UINavigationBar, mtm: MainThreadMarker) {
    let appearance = UINavigationBarAppearance::new(mtm);
    appearance.configureWithOpaqueBackground();
    appearance.setBackgroundColor(Some(&color(|p| p.rail)));
    // The bar's height is fixed, so its title keeps its size, as the system's does. A long
    // press shows it larger.
    if let Some(font) = UIFont::fontWithName_size(ns_string!("SpaceGrotesk-SemiBold"), 17.) {
        let font: &AnyObject = &font;
        // SAFETY: a constant on every iOS, with the kind of value that it expects.
        unsafe {
            let title = NSDictionary::from_slices(&[NSFontAttributeName], &[font]);
            appearance.setTitleTextAttributes(&title);
        }
    }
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
    properties.setFont(&font(style));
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
        label.setFont(Some(&font(style)));
        label.setTextColor(Some(&color(ink)));
    }
    label.setAdjustsFontForContentSizeCategory(true);
    label.setNumberOfLines(lines);
    label
}

pub fn string(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}
