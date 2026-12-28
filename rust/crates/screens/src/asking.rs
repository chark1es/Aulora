//! A question before something happens, and one choice out of several. Any part of the app
//! can open them, with [`Action::Ask`] and [`Action::Pick`]. They lie on what is open in a
//! workspace, stay there through a rotation, and are gone after a restart.
//!
//! What is chosen happens as if someone had tapped on it below. So whoever carries it out
//! looks again whether it is still allowed.

use crate::view::{Action, Button, Row, Shape, Sign, View};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub title: String,
    pub text: String,
    /// What the button says, such as "Delete". Never only "Yes".
    pub word: String,
    /// It takes something away, or can't be undone.
    pub is_danger: bool,
    pub then: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub title: String,
    pub text: Option<String>,
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    /// Can be empty.
    pub detail: String,
    pub is_chosen: bool,
    pub then: Action,
}

impl Choice {
    pub fn new(label: impl Into<String>, is_chosen: bool, then: Action) -> Self {
        Self {
            label: label.into(),
            detail: String::new(),
            is_chosen,
            then,
        }
    }
}

pub(crate) fn question(ask: &Ask) -> View {
    let word = ask.word.as_str();
    let button = if ask.is_danger {
        Button::danger(Action::Continue, word)
    } else {
        Button::main(Action::Continue, word)
    };
    View {
        shape: Shape {
            title: ask.title.clone(),
            text: Some(ask.text.clone()),
            buttons: vec![button, Button::other(Action::Back, "Cancel")],
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

pub(crate) fn choices(pick: &Pick) -> View {
    let text = pick.text.iter().map(|text| Row {
        id: -1,
        detail: text.clone(),
        ..Row::default()
    });
    let options = pick.options.iter().enumerate();
    let options = options.map(|(at, option)| Row {
        id: at as i64,
        title: option.label.clone(),
        detail: option.detail.clone(),
        check: Some(option.is_chosen),
        sign: Sign::One,
        tap: Some((Action::Chosen(at), "Choose")),
        ..Row::default()
    });
    View {
        shape: Shape {
            title: pick.title.clone(),
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: text.chain(options).collect(),
    }
}
