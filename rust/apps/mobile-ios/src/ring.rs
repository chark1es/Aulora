//! The card for a call that rings. It lies over everything in the window, whatever is open.
use std::rc::Rc;

use aulora_screens::calling::Ringing;
use aulora_screens::view::Typed;
use aulora_tokens as tokens;
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, label, string};
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIFontTextStyleHeadline,
    UIFontTextStyleSubheadline, UIImageView, UILayoutConstraintAxis, UIStackView,
    UIStackViewAlignment, UIStackViewDistribution, UIView, UIWindow,
};

use crate::touches::Fresh;
use crate::{app, form};

/// How large the picture of whoever calls is.
const FACE: f64 = 48.;

pub struct Card {
    ringing: Ringing,
    frame: Retained<UIView>,
    image: Retained<UIImageView>,
}

impl Card {
    pub fn new(ringing: &Ringing, window: &UIWindow) -> Self {
        let mtm = window.mtm();
        // SAFETY: constants on every iOS.
        let (headline, small) = unsafe { (UIFontTextStyleHeadline, UIFontTextStyleSubheadline) };
        let gap = f64::from(tokens::space(3));
        let words = UIStackView::new(mtm);
        words.setAxis(UILayoutConstraintAxis::Vertical);
        let title = string(&ringing.title);
        words.addArrangedSubview(&label(&title, headline, 0, |p| p.text, mtm));
        let text = string(&ringing.text);
        words.addArrangedSubview(&label(&text, small, 0, |p| p.text_muted, mtm));
        let image = UIImageView::new(mtm);
        for side in [image.widthAnchor(), image.heightAnchor()] {
            side.constraintEqualToConstant(FACE).setActive(true);
        }
        let top = UIStackView::new(mtm);
        top.setAlignment(UIStackViewAlignment::Center);
        top.setSpacing(gap);
        top.addArrangedSubview(&image);
        top.addArrangedSubview(&words);
        let bar = UIStackView::new(mtm);
        bar.setSpacing(gap);
        bar.setDistribution(UIStackViewDistribution::FillEqually);
        // It comes by itself, and nobody should answer because they tapped on something else.
        let fresh = Fresh::now();
        for own in &ringing.buttons {
            let (means, card) = (own.action.clone(), Rc::clone(&fresh));
            let tap = move || {
                if card.counts() {
                    app::act(&means, &Typed::default());
                }
            };
            let button = form::button(own, tap, mtm);
            fresh.watch(&button, mtm);
            bar.addArrangedSubview(&button);
        }
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setSpacing(gap);
        column.addArrangedSubview(&top);
        column.addArrangedSubview(&bar);

        let frame = UIView::new(mtm);
        frame.setBackgroundColor(Some(&color(|p| p.surface_2)));
        // VoiceOver stays on it, because everything else has to wait.
        frame.setAccessibilityViewIsModal(true, mtm);
        for view in [&*frame, &**column] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
        }
        frame.addSubview(&column);
        window.addSubview(&frame);
        let safe = window.safeAreaLayoutGuide();
        let limits = [
            frame
                .topAnchor()
                .constraintEqualToAnchor(&window.topAnchor()),
            frame
                .leadingAnchor()
                .constraintEqualToAnchor(&window.leadingAnchor()),
            frame
                .trailingAnchor()
                .constraintEqualToAnchor(&window.trailingAnchor()),
            column
                .topAnchor()
                .constraintEqualToAnchor_constant(&safe.topAnchor(), gap),
            column
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&safe.leadingAnchor(), gap),
            column
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&safe.trailingAnchor(), -gap),
            column
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&frame.bottomAnchor(), -gap),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        let card = Self {
            ringing: ringing.clone(),
            frame,
            image,
        };
        card.paint();
        speech::screen_changed(&card.frame);
        card
    }

    /// Whether it says all of that already.
    pub fn shows(&self, ringing: &Ringing) -> bool {
        // The sound isn't drawn.
        let same = Ringing {
            makes_sound: self.ringing.makes_sound,
            ..ringing.clone()
        };
        self.ringing == same
    }

    /// Whoever calls can have a picture that is still coming, and a sheet can have come over it.
    pub fn paint(&self) {
        let (image, _) = app::face(&self.ringing.face, FACE);
        self.image.setImage(Some(&image));
        if let Some(window) = self.frame.superview() {
            window.bringSubviewToFront(&self.frame);
        }
    }

    pub fn close(&self) {
        self.frame.removeFromSuperview();
    }
}
