//! One file of a message in its row: a picture, or the file's name with what it is.
use aulora_api::Id;
use aulora_screens::chat::{Does, Room};
use aulora_screens::files::{File, fit};
use aulora_screens::view::{Action, Typed};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::theme::{color, label, string};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    NSLayoutConstraint, UIControl, UIControlEvents, UIFontTextStyleFootnote, UIImageView, UILabel,
    UIView, UIViewContentMode,
};

use crate::app::{self, Preview};
use crate::touches;

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The longest side of a picture, in points. The narrowest phone has place for it.
const SIDE: f32 = 260.;
/// The shape of a picture that hasn't said its own.
const UNKNOWN: (u32, u32) = (4000, 3000);

pub struct Tile {
    pub frame: Retained<UIControl>,
    account: u64,
    file: File,
    /// Only for a picture that can stand here.
    image: Option<Retained<UIImageView>>,
    words: Retained<UILabel>,
}

/// Puts one view into another, that far from its edges.
pub fn pin(view: &UIView, into: &UIView, gap: f64, mtm: MainThreadMarker) {
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    into.addSubview(view);
    let limits = [
        view.topAnchor()
            .constraintEqualToAnchor_constant(&into.topAnchor(), gap),
        view.bottomAnchor()
            .constraintEqualToAnchor_constant(&into.bottomAnchor(), -gap),
        view.leadingAnchor()
            .constraintEqualToAnchor_constant(&into.leadingAnchor(), gap),
        view.trailingAnchor()
            .constraintEqualToAnchor_constant(&into.trailingAnchor(), -gap),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
}

impl Tile {
    pub fn new(room: &Room, message: &Id, file: &File, mtm: MainThreadMarker) -> Self {
        let frame = UIControl::new(mtm);
        frame.setBackgroundColor(Some(&color(|p| p.surface_2)));
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let words = string(&format!("{}\n{}", file.name, file.detail));
        let words = label(&words, small, 0, |p| p.text, mtm);
        let mut limits = vec![
            frame
                .heightAnchor()
                .constraintGreaterThanOrEqualToConstant(TARGET),
        ];
        let image = file.preview.map(|_| {
            // The place is as large before the picture is there, so no row moves.
            let shape = file.shape.unwrap_or(UNKNOWN);
            let (wide, high) = fit(shape, SIDE, SIDE, TARGET as f32);
            for (side, length) in [(frame.widthAnchor(), wide), (frame.heightAnchor(), high)] {
                limits.push(side.constraintEqualToConstant(f64::from(length)));
            }
            let image = UIImageView::new(mtm);
            image.setContentMode(UIViewContentMode::ScaleAspectFit);
            pin(&image, &frame, 0., mtm);
            words.setHidden(true);
            image
        });
        if image.is_some() {
            // It only stands in for the picture, and may not make the place larger.
            words.setNumberOfLines(2);
        }
        pin(&words, &frame, f64::from(tokens::space(2)), mtm);
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        // One that isn't there can't be opened. A tap then does what it does on the message.
        frame.setUserInteractionEnabled(file.kind.is_some());
        let open = Action::Message(
            room.clone(),
            message.clone(),
            Does::OpenFile(file.id.clone()),
        );
        let tap = move || {
            if let Some(open) = touches::tap(Some(open.clone())) {
                app::act(&open, &Typed::default());
            }
        };
        frame.addAction_forControlEvents(
            &action("", None, tap, mtm),
            UIControlEvents::TouchUpInside,
        );
        Self {
            frame,
            account: room.account,
            file: file.clone(),
            image,
            words,
        }
    }

    /// Shows the picture once it is there. Asks for it before that.
    pub fn paint(&self) {
        let Some(image) = &self.image else { return };
        if image.image().is_some() {
            return;
        }
        match app::preview(self.account, &self.file) {
            Preview::Here(picture) => {
                image.setImage(Some(&picture));
                self.words.setHidden(true);
            }
            Preview::Coming => self.words.setHidden(true),
            Preview::Nothing => self.words.setHidden(false),
        }
    }
}
