//! Whom someone chooses for a new conversation.

use aulora_api::{
    Id,
    access::MAX_GROUP,
    people::Person,
};

/// The people of a conversation that isn't there yet, in the order in which they were chosen.
/// It stays the same while someone looks for others by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choosing(Vec<Id>);

impl Choosing {
    pub fn chosen(&self) -> &[Id] {
        &self.0
    }

    pub fn has(&self, user: &Id) -> bool {
        self.0.contains(user)
    }

    /// Whether this person can be in a conversation with `me`. No bot can.
    pub fn offers(person: &Person, me: &Id) -> bool {
        let member = person.member.as_ref();
        person.user != *me && member.is_some_and(|member| !member.bot)
    }

    pub fn toggle(&mut self, user: Id) {
        if self.has(&user) {
            self.0.retain(|other| *other != user);
        } else {
            self.0.push(user);
        }
    }

    /// Takes out whoever has left.
    pub fn keep(&mut self, is_there: impl Fn(&Id) -> bool) {
        self.0.retain(|user| is_there(user));
    }

    /// Why it can't begin like this.
    pub fn problem(&self) -> Option<String> {
        // The person themselves counts too.
        if self.0.is_empty() {
            Some("Choose one person, or several for a group.".to_owned())
        } else if self.0.len() >= MAX_GROUP {
            Some(format!(
                "A conversation can have at most {MAX_GROUP} people, with you."
            ))
        } else {
            None
        }
    }

    /// What the button says.
    pub fn label(&self) -> String {
        match self.0.len() {
            0 | 1 => "Start the conversation".to_owned(),
            others => format!("Start a group of {}", others + 1),
        }
    }
}
