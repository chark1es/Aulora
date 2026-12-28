//! A screen's title in the navigation bar, over the preview's offline cue.
use objc2::MainThreadMarker;
use objc2::runtime::ProtocolObject;
use objc2_foundation::ns_string;
use objc2_ui_kit::{
    NSObjectUIAccessibility, UIAccessibilityTraitHeader, UIContentSizeCategoryLarge,
    UIFontTextStyleCaption2, UIFontTextStyleHeadline, UILargeContentViewerInteraction,
    UILayoutConstraintAxis, UINavigationItem, UIStackView, UIStackViewAlignment, UIView,
};

use aulora_ui_uikit::theme::{label, string};

/// Shows `title` with "Offline" under it. VoiceOver reads them as one heading,
/// with the full explanation.
pub fn show(item: &UINavigationItem, title: &str, mtm: MainThreadMarker) {
    // SAFETY: constants on every supported iOS.
    let (headline, caption) = unsafe { (UIFontTextStyleHeadline, UIFontTextStyleCaption2) };
    let title = string(title);
    let offline = ns_string!("Offline");
    let stack = UIStackView::new(mtm);
    stack.setAxis(UILayoutConstraintAxis::Vertical);
    stack.setAlignment(UIStackViewAlignment::Center);
    stack.addArrangedSubview(&label(&title, headline, 1, |p| p.text, mtm));
    stack.addArrangedSubview(&label(offline, caption, 1, |p| p.rail_text, mtm));

    // The bar has a fixed height, so like the system's own titles, these keep
    // their size and a long press enlarges them.
    // SAFETY: a constant on every supported iOS.
    stack.setMaximumContentSizeCategory(Some(unsafe { UIContentSizeCategoryLarge }));
    enlarge_on_press(&stack, mtm);
    stack.setLargeContentTitle(Some(&title));

    stack.setIsAccessibilityElement(true, mtm);
    stack.setAccessibilityLabel(Some(&title), mtm);
    let explanation = ns_string!("Offline preview. Messages stay on this device.");
    stack.setAccessibilityValue(Some(explanation), mtm);
    // SAFETY: a constant on every supported iOS.
    stack.setAccessibilityTraits(unsafe { UIAccessibilityTraitHeader }, mtm);
    item.setTitleView(Some(&stack));
}

/// Shows a bar view's large content title while it's held, at the largest text
/// sizes. The system's own bar buttons already do this.
pub fn enlarge_on_press(view: &UIView, mtm: MainThreadMarker) {
    view.setShowsLargeContentViewer(true);
    view.setUserInteractionEnabled(true);
    let viewer = UILargeContentViewerInteraction::new(mtm);
    view.addInteraction(ProtocolObject::from_ref(&*viewer));
}
