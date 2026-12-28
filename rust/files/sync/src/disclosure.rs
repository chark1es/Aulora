//! What a person is told before they link a file, in the words they are to see. The
//! server shows all of it, and links nothing before it has been confirmed.

use crate::rules::{
    EARLY_PURGE, PIN_HEADROOM, PIN_LIMIT, PIN_ORDINARY,
    sharing::{ACT_MS, LEARN_MS},
};

/// Each is a paragraph of its own.
pub fn before_linking() -> Vec<String> {
    let minutes = (LEARN_MS + ACT_MS) / 60_000;
    vec![
        format!(
            "When a save from Aulora replaces somebody's version in Drive, Aulora keeps that \
             version. For that it marks it Keep Forever in Drive, permanently. Each uses one of \
             the file's {PIN_LIMIT} places and its Drive storage. Aulora uses no more than \
             {PIN_HEADROOM}, keeps a copy of its own, and never removes versions from Drive's \
             history. The last ones, from {PIN_ORDINARY} on, are only for versions that a save \
             from Aulora may have replaced. If somebody saves several times in a row in Drive, \
             the versions in between are then only in Drive's own history."
        ),
        format!(
            "Once a file has {EARLY_PURGE} versions that nobody keeps, Drive may delete old ones \
             before their 30 days are over."
        ),
        "A change that leaves no trace in Drive's history, file details or change log can't be \
         noticed or recovered."
            .to_owned(),
        format!(
            "If a file changes in Aulora and in Drive at once, Aulora puts its version into Drive \
             as a separate copy, for exactly the people who can see the original. Somebody who \
             loses access to the original can go on seeing that copy for up to {minutes} minutes. \
             It takes longer if Drive doesn't answer or refuses, or if this server isn't running. \
             Nothing new is added to the copy until they have lost it. If Drive refuses, the \
             person whose Drive account is used is told."
        ),
        "Everybody who can change the file in Aulora changes it in Drive too, and Drive shows \
         your name for it. If other people get to use it, for example because somebody comes into \
         a private channel, nothing goes to Drive until you agree. In a channel that is open to \
         the whole workspace nobody asks you, not even about people who join later."
            .to_owned(),
        "Who can see the file in Drive is decided there. If somebody shares it with others in \
         Drive, Aulora goes on sending to it and doesn't ask you."
            .to_owned(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_names_every_bound_there_is() {
        let said = before_linking().join("\n");
        for bound in [
            "200 places",
            "than 180",
            "from 120 on",
            "100 versions",
            "90 minutes",
            "until you agree",
            "who join later",
            "shares it with others in Drive",
        ] {
            assert!(said.contains(bound), "{bound}: {said}");
        }
    }
}
