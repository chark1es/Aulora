//! Rows of a file that aren't only words: a page of a PDF, as wide as the list, and a row of a
//! table with its cells beside each other. `list` says what VoiceOver reads for them.
use aulora_screens::view::{Cell, Cells, Wide};
use aulora_tokens as tokens;
use aulora_ui_uikit::theme::{color, label, string};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    NSLayoutConstraint, UIColor, UIFontTextStyleFootnote, UIFontTextStyleHeadline,
    UIFontTextStyleSubheadline, UIImageView, UILayoutConstraintAxis, UIStackView,
    UIStackViewAlignment, UIStackViewDistribution, UITableViewCell, UIView, UIViewContentMode,
};

use crate::app::{self, Preview};

/// Room for the number of a row, in points. A long one is written smaller.
const NUMBER: f64 = 36.;

/// Takes everything out of a cell that another row has left there.
fn emptied(cell: &UITableViewCell) -> Retained<UIView> {
    let content = cell.contentView();
    for old in content.subviews().to_vec() {
        old.removeFromSuperview();
    }
    content
}

/// Puts `view` into the cell, with this much room beside, and above and below.
fn put(content: &UIView, view: &UIView, (beside, above): (f64, f64), mtm: MainThreadMarker) {
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    content.addSubview(view);
    let bottom = view
        .bottomAnchor()
        .constraintEqualToAnchor_constant(&content.bottomAnchor(), -above);
    // It can give way while the table still guesses the row's height.
    bottom.setPriority(999.);
    let limits = [
        view.topAnchor()
            .constraintEqualToAnchor_constant(&content.topAnchor(), above),
        view.leadingAnchor()
            .constraintEqualToAnchor_constant(&content.leadingAnchor(), beside),
        view.trailingAnchor()
            .constraintEqualToAnchor_constant(&content.trailingAnchor(), -beside),
        bottom,
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
}

/// A page. True if its picture is still coming.
pub fn page(cell: &UITableViewCell, wide: &Wide, mtm: MainThreadMarker) -> bool {
    let content = emptied(cell);
    let gap = f64::from(tokens::space(2));
    let image = UIImageView::new(mtm);
    image.setContentMode(UIViewContentMode::ScaleAspectFit);
    // It is as high as its page before the picture is there, so nothing moves later.
    let shape = wide.height(1.);
    image
        .heightAnchor()
        .constraintEqualToAnchor_multiplier(&image.widthAnchor(), shape)
        .setActive(true);
    put(&content, &image, (gap, gap), mtm);
    let width = cell.bounds().size.width - 2. * gap;
    let (state, is_coming) = match app::wide(wide, width) {
        Preview::Here(picture) => {
            image.setImage(Some(&picture));
            image.setBackgroundColor(Some(&UIColor::whiteColor()));
            return false;
        }
        Preview::Coming => ("Loading…", true),
        Preview::Nothing => ("This page didn’t load.", false),
    };
    image.setBackgroundColor(Some(&color(|p| p.surface_2)));
    // SAFETY: a constant on every iOS.
    let small = unsafe { UIFontTextStyleFootnote };
    let state = label(&string(state), small, 0, |p| p.text_muted, mtm);
    state.setTranslatesAutoresizingMaskIntoConstraints(false);
    content.addSubview(&state);
    let limits = [
        state
            .centerXAnchor()
            .constraintEqualToAnchor(&image.centerXAnchor()),
        state
            .centerYAnchor()
            .constraintEqualToAnchor(&image.centerYAnchor()),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
    is_coming
}

fn words(cell: &Cell, mtm: MainThreadMarker) -> Retained<UIView> {
    // SAFETY: constants on every iOS.
    let (plain, strong) = unsafe { (UIFontTextStyleSubheadline, UIFontTextStyleHeadline) };
    let style = if cell.is_strong { strong } else { plain };
    let words = label(&string(&cell.words), style, 0, |p| p.text, mtm);
    if !cell.is_end {
        return Retained::into_super(words);
    }
    // At the end of its place, whichever side that is in someone's language.
    let place = UIStackView::new(mtm);
    place.setAxis(UILayoutConstraintAxis::Vertical);
    place.setAlignment(UIStackViewAlignment::Trailing);
    place.addArrangedSubview(&words);
    Retained::into_super(place)
}

/// A row of a table.
pub fn cells(cell: &UITableViewCell, cells: &Cells, mtm: MainThreadMarker) {
    let content = emptied(cell);
    let gap = f64::from(tokens::space(2));
    let row = UIStackView::new(mtm);
    row.setSpacing(gap);
    row.setAlignment(UIStackViewAlignment::Top);
    if let Some(number) = &cells.number {
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let number = label(&string(number), small, 1, |p| p.text_muted, mtm);
        // All of them take the same, so that the columns stand below each other.
        let width = number.widthAnchor().constraintEqualToConstant(NUMBER);
        width.setActive(true);
        number.setAdjustsFontSizeToFitWidth(true);
        row.addArrangedSubview(&number);
    }
    let all = UIStackView::new(mtm);
    all.setSpacing(gap);
    all.setAlignment(UIStackViewAlignment::Top);
    all.setDistribution(UIStackViewDistribution::FillEqually);
    for one in &cells.all {
        all.addArrangedSubview(&words(one, mtm));
    }
    row.addArrangedSubview(&all);
    put(&content, &row, (f64::from(tokens::space(4)), gap), mtm);
}
