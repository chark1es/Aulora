//! One file of a message in its row: a picture, or the file's name with what it is.
use std::rc::Rc;

use aulora_api::Id;
use aulora_screens::chat::{Does, Room};
use aulora_screens::files::{File, fit};
use aulora_screens::pictures::What;
use aulora_screens::playing::Stage as How;
use aulora_screens::standing::stand_in;
use aulora_screens::view::{Action, Typed};
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::theme::{color, label, letter, string};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::NSArray;
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIButton, UIButtonConfiguration, UIControl,
    UIControlEvents, UIFontTextStyleFootnote, UIImage, UIImageView, UILabel,
    UILayoutConstraintAxis, UIStackView, UIView, UIViewContentMode,
};

use crate::app::{self, Preview};
use crate::play::Stage;
use crate::{image as pictures, touches};

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The longest side of a picture, in points. The narrowest phone has place for it.
const SIDE: f32 = 260.;
/// The shape of a picture that hasn't said its own.
const UNKNOWN: (u32, u32) = (4000, 3000);

pub struct Tile {
    pub frame: Retained<UIView>,
    account: u64,
    file: File,
    /// Only for a picture that can stand here.
    image: Option<Retained<UIImageView>>,
    /// A few soft colors below it, until it is there.
    stands_in: Option<Retained<UIImageView>>,
    words: Retained<UILabel>,
    /// For a film or a sound, the button that plays it.
    press: Option<Retained<UIButton>>,
    /// Where it plays, once it does.
    stage: Option<Rc<Stage>>,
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

fn colors(file: &File) -> Option<Retained<UIImage>> {
    let small = stand_in(file.blurhash.as_deref()?, file.shape)?;
    // As large as it is.
    pictures::of_bytes(&small, 32).map(|(image, _)| image)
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
        let mut stands_in = None;
        let image = file.preview.map(|_| {
            // The place is as large before the picture is there, so no row moves.
            let shape = file.shape.unwrap_or(UNKNOWN);
            let (wide, high) = fit(shape, SIDE, SIDE, TARGET as f32);
            for (side, length) in [(frame.widthAnchor(), wide), (frame.heightAnchor(), high)] {
                limits.push(side.constraintEqualToConstant(f64::from(length)));
            }
            stands_in = colors(file).map(|colors| {
                let view = UIImageView::new(mtm);
                view.setContentMode(UIViewContentMode::ScaleToFill);
                view.setImage(Some(&colors));
                pin(&view, &frame, 0., mtm);
                view
            });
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
        let mut this = Self {
            frame: Retained::into_super(frame),
            account: room.account,
            file: file.clone(),
            image,
            stands_in,
            words,
            press: None,
            stage: None,
        };
        if let Some(plays) = &file.plays {
            this.add_player(plays, mtm);
        }
        this
    }

    /// Below the name: how far it is, and a button, or what plays. A tap on the name still opens
    /// the file on a screen of its own.
    fn add_player(&mut self, plays: &How, mtm: MainThreadMarker) {
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.addArrangedSubview(&self.frame);
        column.setBackgroundColor(Some(&color(|p| p.surface_2)));
        if let Some(words) = plays.words() {
            // SAFETY: a constant on every iOS.
            let small = unsafe { UIFontTextStyleFootnote };
            let words = label(&string(words), small, 0, |p| p.text_muted, mtm);
            let line = UIView::new(mtm);
            pin(&words, &line, f64::from(tokens::space(2)), mtm);
            column.addArrangedSubview(&line);
        }
        if let Some((does, title)) = plays.press(self.account, &What::message(&self.file.id)) {
            let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
            look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
            letter(&look);
            let run = move || {
                if let Some(does) = touches::tap(Some(does.clone())) {
                    app::act(&does, &Typed::default());
                }
            };
            let run = action(title, None, run, mtm);
            let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&run));
            let spoken = string(&format!("{title} {}", self.file.name));
            button.setAccessibilityLabel(Some(&spoken), mtm);
            button
                .heightAnchor()
                .constraintGreaterThanOrEqualToConstant(TARGET)
                .setActive(true);
            column.addArrangedSubview(&button);
            self.press = Some(button);
        }
        let track = app::track().filter(|_| *plays == How::There);
        if let Some(track) = track {
            let stage = Stage::new(&track, Some(&self.file.name), mtm);
            column.addArrangedSubview(stage.view());
            self.stage = Some(stage);
        }
        column
            .widthAnchor()
            .constraintEqualToConstant(f64::from(SIDE))
            .setActive(true);
        self.frame = Retained::into_super(column);
    }

    /// What VoiceOver finds beside the words of the message, in this order.
    pub fn parts(&self) -> Vec<&UIView> {
        let press = self.press.iter().map(|press| &***press as &UIView);
        let stage = self.stage.iter().flat_map(|stage| stage.parts());
        press.chain(stage).collect()
    }

    fn end_standing_in(&self) {
        if let Some(colors) = &self.stands_in {
            colors.setHidden(true);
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
                // The picture can have holes.
                self.end_standing_in();
            }
            Preview::Coming => self.words.setHidden(true),
            Preview::Nothing => {
                self.words.setHidden(false);
                self.end_standing_in();
            }
        }
    }
}
