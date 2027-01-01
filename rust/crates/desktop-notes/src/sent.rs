//! The form above the library, while the server does what somebody has sent from it. Its answer is
//! about what was in the form then, and they can have gone on writing, or begun with something else.

use aulora_notebook::words;

/// What is in the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filled {
    pub name: String,
    pub color: String,
}

/// What is in the form when the answer comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// Just what was sent. The form is done with.
    Same,
    /// They have written on.
    WroteOn,
    /// It was closed, and can be open for something else.
    Other,
}

#[derive(Debug)]
pub(crate) struct Sent {
    /// Each time that a form opens or closes it is another one.
    pub round: u64,
    pub filled: Filled,
}

impl Sent {
    pub fn then(&self, round: u64, now: &Filled) -> Then {
        if self.round != round {
            Then::Other
        } else if self.filled == *now {
            Then::Same
        } else {
            Then::WroteOn
        }
    }

    /// Beside a form that stays open.
    pub fn done(&self) -> String {
        words::done(self.filled.name.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(name: &str, color: &str) -> Filled {
        Filled {
            name: name.into(),
            color: color.into(),
        }
    }

    #[test]
    fn an_answer_closes_only_the_form_that_it_is_about() {
        let sent = Sent {
            round: 3,
            filled: filled("Autmn", "#c2410c"),
        };
        assert_eq!(sent.then(3, &filled("Autmn", "#c2410c")), Then::Same);
        // Somebody corrects the name while they wait, or chooses another color.
        assert_eq!(sent.then(3, &filled("Autumn", "#c2410c")), Then::WroteOn);
        assert_eq!(sent.then(3, &filled("Autmn", "#15803d")), Then::WroteOn);
        // They have closed it, and perhaps begun with the next one.
        assert_eq!(sent.then(4, &filled("Autmn", "#c2410c")), Then::Other);
        assert_eq!(sent.then(5, &filled("", "#c2410c")), Then::Other);
        assert!(sent.done().starts_with("“Autmn” is saved."));
    }
}
