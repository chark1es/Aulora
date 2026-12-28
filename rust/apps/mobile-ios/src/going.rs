//! The files that go with a message, in a list above its field.
use std::cell::RefCell;

use aulora_screens::files::Going;
use aulora_tokens as tokens;
use aulora_ui_uikit::speech;
use aulora_ui_uikit::theme::{color, label, string};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, ns_string};
use objc2_ui_kit::{
    NSLayoutConstraint, NSObjectUIAccessibility, UIFontTextStyleFootnote, UILabel,
    UILayoutConstraintAxis, UIScrollView, UIStackView, UIStackViewAlignment,
};

use crate::app;
use crate::talk::Talk;

/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// More rows than that scroll. The half one shows that there are more.
const ROWS: f64 = 3.5;

pub struct List {
    pub frame: Retained<UIScrollView>,
    column: Retained<UIStackView>,
    /// Never borrowed across a call to UIKit.
    rows: RefCell<Vec<(Going, Retained<UILabel>)>>,
}

impl List {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = UIScrollView::new(mtm);
        frame.setHidden(true);
        let column = UIStackView::new(mtm);
        column.setAxis(UILayoutConstraintAxis::Vertical);
        column.setTranslatesAutoresizingMaskIntoConstraints(false);
        frame.addSubview(&column);
        let (content, seen) = (frame.contentLayoutGuide(), frame.frameLayoutGuide());
        let edge = f64::from(tokens::space(4));
        // As high as its rows, as long as they are few.
        let height = seen
            .heightAnchor()
            .constraintEqualToAnchor(&content.heightAnchor());
        height.setPriority(750.);
        let limits = [
            column
                .topAnchor()
                .constraintEqualToAnchor(&content.topAnchor()),
            column
                .bottomAnchor()
                .constraintEqualToAnchor(&content.bottomAnchor()),
            column
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&seen.leadingAnchor(), edge),
            column
                .trailingAnchor()
                .constraintEqualToAnchor_constant(&seen.trailingAnchor(), -edge),
            height,
            seen.heightAnchor()
                .constraintLessThanOrEqualToConstant(TARGET * ROWS),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&limits), mtm);
        Self {
            frame,
            column,
            rows: RefCell::default(),
        }
    }

    pub fn count(&self) -> usize {
        self.rows.borrow().len()
    }

    /// Only the words of a row change while its file is on its way, so that a screen reader
    /// stays where it is.
    pub fn show(&self, talk: &Talk, account: u64, files: Vec<Going>, mtm: MainThreadMarker) {
        let old = self.rows.borrow().clone();
        if old.iter().map(|(file, _)| file).eq(&files) {
            return;
        }
        for file in files.iter().filter(|file| file.is_stuck) {
            let was_stuck = old
                .iter()
                .any(|(own, _)| own.file == file.file && own.is_stuck);
            if !was_stuck {
                speech::say(&file.spoken(), mtm);
            }
        }
        let same = |(own, _): &(Going, _), new: &Going| {
            (own.file, &own.name, own.is_stuck, own.can_retry)
                == (new.file, &new.name, new.is_stuck, new.can_retry)
        };
        let is_same = old.len() == files.len() && old.iter().zip(&files).all(|(a, b)| same(a, b));
        let rows = if is_same {
            let labels = old.into_iter().map(|(_, label)| label);
            files.into_iter().zip(labels).collect()
        } else {
            for row in self.column.arrangedSubviews().to_vec() {
                row.removeFromSuperview();
            }
            let new = files.into_iter().map(|file| {
                let label = self.add(talk, account, &file, mtm);
                (file, label)
            });
            new.collect::<Vec<_>>()
        };
        for (file, label) in &rows {
            label.setText(Some(&string(&format!("{}\n{}", file.name, file.detail))));
            label.setAccessibilityLabel(Some(&string(&file.spoken())), mtm);
        }
        self.frame.setHidden(rows.is_empty());
        self.rows.replace(rows);
    }

    fn add(
        &self,
        talk: &Talk,
        account: u64,
        going: &Going,
        mtm: MainThreadMarker,
    ) -> Retained<UILabel> {
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let words = label(ns_string!(""), small, 3, |p| p.text, mtm);
        if going.is_stuck {
            // SAFETY: the property accepts any color.
            unsafe { words.setTextColor(Some(&color(|p| p.danger))) };
        }
        let row = UIStackView::new(mtm);
        row.setAlignment(UIStackViewAlignment::Center);
        row.addArrangedSubview(&words);
        let across = UILayoutConstraintAxis::Horizontal;
        let file = going.file;
        let mut buttons = Vec::new();
        if going.can_retry {
            let again = move |_: &Talk| app::try_again(account, file);
            buttons.push(("Try again", talk.button("Try again", false, again)));
        }
        let out = move |_: &Talk| app::take_out(account, file);
        buttons.push(("Remove", talk.button("Remove", false, out)));
        for (title, button) in buttons {
            button.setContentHuggingPriority_forAxis(1000., across);
            button.setContentCompressionResistancePriority_forAxis(1000., across);
            // There can be several of them.
            let spoken = string(&format!("{title}, {}", going.name));
            button.setAccessibilityLabel(Some(&spoken), mtm);
            row.addArrangedSubview(&button);
        }
        self.column.addArrangedSubview(&row);
        words
    }
}
