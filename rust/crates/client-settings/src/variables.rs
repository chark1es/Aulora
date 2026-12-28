//! The server's variables: which of them someone looks for.

use aulora_api::{
    administration::{Place, Variable},
    identity::Source,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Which {
    #[default]
    All,
    /// An owner has changed them in the app.
    Changed,
    /// They can be changed there.
    Changeable,
    /// Only whoever runs the server can change them.
    Fixed,
}

impl Which {
    pub const ALL: [Self; 4] = [Self::All, Self::Changed, Self::Changeable, Self::Fixed];

    pub fn words(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Changed => "Changed here",
            Self::Changeable => "Can be changed here",
            Self::Fixed => "Only in the deployment",
        }
    }
}

/// Whether this one is among them, and has `text` in its name, group or description.
pub fn matches(variable: &Variable, which: Which, text: &str) -> bool {
    let among = match which {
        Which::All => true,
        Which::Changed => variable.source == Source::Owner,
        Which::Changeable => variable.place != Place::Deployment,
        Which::Fixed => variable.place == Place::Deployment,
    };
    let text = text.trim().to_ascii_lowercase();
    let has = |part: &str| part.to_ascii_lowercase().contains(&text);
    among && (has(&variable.key) || has(&variable.group) || has(&variable.help))
}

pub fn source(source: Source) -> &'static str {
    match source {
        Source::Environment => "From the deployment",
        Source::Owner => "Set here",
        Source::Unset => "Not set",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_is_found_by_any_of_its_words() {
        let variable = Variable {
            key: "TURN_URLS".into(),
            group: "Calls".into(),
            help: "Where the relay is".into(),
            default: String::new(),
            secret: false,
            place: Place::Here,
            source: Source::Owner,
            value: None,
            updated_at: None,
        };
        for text in ["", " turn", "CALLS", "relay"] {
            assert!(matches(&variable, Which::All, text), "{text}");
        }
        assert!(!matches(&variable, Which::All, "mail"));
        assert!(
            matches(&variable, Which::Changed, "") && matches(&variable, Which::Changeable, "")
        );
        assert!(!matches(&variable, Which::Fixed, ""));
    }
}
