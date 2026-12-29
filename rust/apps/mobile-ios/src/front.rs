//! What lies over every screen of a window: the card of a call that rings, and over that a cover
//! while the app hides itself. The card says who calls, so it is hidden as well.
use std::cell::RefCell;

use aulora_screens::calling::Ringing;
use aulora_ui_uikit::theme::color;
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_ui_kit::{UIView, UIViewAutoresizing, UIWindow};

use crate::gate;
use crate::ring::Card;

#[derive(Default)]
pub struct Front {
    card: RefCell<Option<Card>>,
    cover: RefCell<Option<Retained<UIView>>>,
}

impl Front {
    /// Shows the call that rings, or takes it away.
    pub fn show_ringing(&self, ringing: Option<&Ringing>, window: &UIWindow) {
        gate::rings(ringing.map(|ringing| (ringing.account, ringing.call.clone())));
        let old = self.card.take();
        let card = match (old, ringing) {
            (Some(old), Some(ringing)) if old.shows(ringing) => {
                old.paint();
                Some(old)
            }
            (old, ringing) => {
                if let Some(old) = old {
                    old.close();
                }
                ringing.map(|ringing| Card::new(ringing, window))
            }
        };
        self.card.replace(card);
        self.raise(window);
    }

    /// Hides everything in the window. It is no screen, so whatever is open stays open.
    pub fn cover(&self, window: &UIWindow) {
        if self.cover.borrow().is_none() {
            let cover = UIView::new(window.mtm());
            cover.setBackgroundColor(Some(&color(|p| p.bg)));
            cover.setFrame(window.bounds());
            cover.setAutoresizingMask(
                UIViewAutoresizing::FlexibleWidth | UIViewAutoresizing::FlexibleHeight,
            );
            window.addSubview(&cover);
            self.cover.replace(Some(cover));
        }
        gate::hides(true);
        self.raise(window);
    }

    pub fn uncover(&self) {
        if let Some(cover) = self.cover.take() {
            cover.removeFromSuperview();
        }
        gate::hides(false);
    }

    /// A card or a sheet can have come since.
    fn raise(&self, window: &UIWindow) {
        if let Some(cover) = &*self.cover.borrow() {
            window.bringSubviewToFront(cover);
        }
    }

    /// Whether nothing lies over the cover.
    #[cfg(feature = "trial")]
    pub fn hides_all(&self, window: &UIWindow) -> bool {
        let cover = self.cover.borrow().clone();
        let last = window.subviews().lastObject();
        cover.is_some_and(|cover| last.is_some_and(|last| last == cover))
    }
}
