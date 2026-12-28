//! What someone may do with messages. It decides what a client offers. The
//! server checks every request again, by the same rules.
use aulora_api::{
    Id,
    access::{Channel, Permission},
    chat::Message,
};

/// Why something isn't possible now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// They can read, and not take part, until this time.
    Timeout(i64),
    Archived,
    /// Their roles don't allow it.
    NotAllowed,
    Deleted,
    /// The server wrote it.
    System,
    /// A reply has no thread of its own.
    IsReply,
}

impl Refusal {
    /// In place of the composer.
    pub fn message(self) -> &'static str {
        match self {
            Self::Timeout(_) => "You're in a timeout. You can read, but not take part.",
            Self::Archived => "This channel is archived.",
            Self::NotAllowed => "You can't write here.",
            Self::Deleted => "That message was deleted.",
            Self::System => "That line can't be changed.",
            Self::IsReply => "A reply can't have a thread of its own.",
        }
    }
}

/// One person in one channel at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    pub channel: &'a Channel,
    pub user: &'a Id,
    /// From [`aulora_api::access::Me`].
    pub timeout_until: Option<i64>,
    pub now: i64,
}

type Allowed = Result<(), Refusal>;

impl Rights<'_> {
    fn has(&self, permission: Permission) -> bool {
        self.channel.permissions.has(permission)
    }

    fn need(&self, permission: Permission) -> Allowed {
        if self.has(permission) {
            Ok(())
        } else {
            Err(Refusal::NotAllowed)
        }
    }

    fn takes_part(&self) -> Allowed {
        match self.timeout_until {
            Some(until) if until > self.now => Err(Refusal::Timeout(until)),
            _ => Ok(()),
        }
    }

    fn open(&self) -> Allowed {
        self.takes_part()?;
        if self.channel.archived {
            Err(Refusal::Archived)
        } else {
            Ok(())
        }
    }

    pub fn read(&self) -> bool {
        self.has(Permission::ReadHistory)
    }

    pub fn send(&self) -> Allowed {
        self.open()?;
        self.need(Permission::SendMessages)
    }

    /// Whether they can add files to what they send.
    pub fn attach(&self) -> Allowed {
        self.send()?;
        self.need(Permission::AttachFiles)
    }

    /// Whether they can reply in the thread of this message.
    pub fn reply(&self, root: &Message) -> Allowed {
        self.send()?;
        if root.thread.is_some() {
            return Err(Refusal::IsReply);
        }
        if root.deleted_at.is_some() {
            return Err(Refusal::Deleted);
        }
        self.need(Permission::SendInThreads)?;
        if root.replies.is_none() {
            self.need(Permission::CreateThreads)?;
        }
        Ok(())
    }

    /// A reply can't call everyone, and nobody can in a conversation.
    pub fn mention_everyone(&self, in_thread: bool) -> bool {
        !in_thread
            && !self.channel.kind.is_direct()
            && self.send().is_ok()
            && self.has(Permission::MentionEveryone)
    }

    fn change(&self, message: &Message) -> Allowed {
        if message.deleted_at.is_some() {
            return Err(Refusal::Deleted);
        }
        if message.author != *self.user {
            self.need(Permission::ManageMessages)?;
        }
        Ok(())
    }

    pub fn edit(&self, message: &Message) -> Allowed {
        self.open()?;
        if message.system.is_some() {
            return Err(Refusal::System);
        }
        self.change(message)
    }

    /// Also in an archived channel.
    pub fn delete(&self, message: &Message) -> Allowed {
        self.takes_part()?;
        self.change(message)
    }

    pub fn pin(&self, message: &Message) -> Allowed {
        // One can be unpinned in an archived channel.
        if message.pinned_at.is_some() {
            self.takes_part()?;
        } else {
            self.open()?;
        }
        self.need(Permission::PinMessages)?;
        if message.system.is_some() {
            Err(Refusal::System)
        } else if message.deleted_at.is_some() {
            Err(Refusal::Deleted)
        } else {
            Ok(())
        }
    }

    /// Whether a message can have files. In a thread, ask [`Self::reply`] too.
    pub fn attach(&self) -> Allowed {
        self.send()?;
        self.need(Permission::AttachFiles)
    }

    pub fn react(&self, message: &Message) -> Allowed {
        self.open()?;
        self.need(Permission::AddReactions)?;
        if message.deleted_at.is_some() {
            Err(Refusal::Deleted)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::tests::message;
    use aulora_api::{
        access::{ChannelKind, Permissions},
        chat::{Replies, System},
    };

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn channel(kind: ChannelKind, permissions: &[Permission]) -> Channel {
        Channel {
            id: id("c"),
            kind,
            category: None,
            name: None,
            topic: None,
            position: 0,
            private: false,
            archived: false,
            joined: false,
            permissions: Permissions::of(permissions),
            people: vec![],
        }
    }
    fn rights<'a>(channel: &'a Channel, user: &'a Id) -> Rights<'a> {
        Rights {
            channel,
            user,
            timeout_until: Some(10),
            now: 10,
        }
    }

    const MEMBER: [Permission; 3] = [
        Permission::SendMessages,
        Permission::SendInThreads,
        Permission::AddReactions,
    ];

    #[test]
    fn people_change_their_own_words_and_moderators_everyones() {
        let (mira, theo) = (id("mira"), id("theo"));
        let own = message(1, "mira", "a");
        let open = channel(ChannelKind::Text, &MEMBER);
        assert!(rights(&open, &mira).edit(&own).is_ok());
        assert!(rights(&open, &mira).delete(&own).is_ok());
        assert_eq!(rights(&open, &theo).edit(&own), Err(Refusal::NotAllowed));
        let moderated = channel(ChannelKind::Text, &[Permission::ManageMessages]);
        assert!(rights(&moderated, &theo).edit(&own).is_ok());
        assert!(rights(&moderated, &theo).delete(&own).is_ok());
        assert_eq!(
            rights(&moderated, &theo).pin(&own),
            Err(Refusal::NotAllowed)
        );

        let mut line = own.clone();
        line.system = Some(System {
            kind: "pin".into(),
            target: None,
        });
        assert_eq!(rights(&open, &mira).edit(&line), Err(Refusal::System));
        assert!(rights(&open, &mira).delete(&line).is_ok());
        let mut gone = own;
        gone.deleted_at = Some(5);
        for refused in [
            rights(&open, &mira).edit(&gone),
            rights(&open, &mira).delete(&gone),
            rights(&open, &mira).react(&gone),
            rights(&open, &mira).reply(&gone),
        ] {
            assert_eq!(refused, Err(Refusal::Deleted));
        }
    }

    #[test]
    fn an_archived_channel_can_be_cleaned_up_and_nothing_else() {
        let mira = id("mira");
        let mut old = channel(ChannelKind::Text, &[Permission::Administrator]);
        old.archived = true;
        let mut own = message(1, "mira", "a");
        let rights = rights(&old, &mira);
        for refused in [
            rights.send(),
            rights.edit(&own),
            rights.react(&own),
            rights.pin(&own),
        ] {
            assert_eq!(refused, Err(Refusal::Archived));
        }
        assert!(rights.delete(&own).is_ok() && rights.read());
        own.pinned_at = Some(1);
        assert!(rights.pin(&own).is_ok());
    }

    #[test]
    fn a_timeout_ends_at_its_time() {
        let mira = id("mira");
        let all = channel(ChannelKind::Text, &[Permission::Administrator]);
        let own = message(1, "mira", "a");
        let mut rights = rights(&all, &mira);
        assert!(rights.send().is_ok());
        rights.now = 9;
        for refused in [rights.send(), rights.delete(&own), rights.pin(&own)] {
            assert_eq!(refused, Err(Refusal::Timeout(10)));
        }
        assert!(rights.read());
    }

    #[test]
    fn starting_a_thread_takes_a_right_of_its_own() {
        let mira = id("mira");
        let open = channel(ChannelKind::Text, &MEMBER);
        let rights = rights(&open, &mira);
        let mut root = message(1, "theo", "a");
        assert_eq!(rights.reply(&root), Err(Refusal::NotAllowed));
        root.replies = Some(Replies {
            count: 1,
            last_at: 1,
            people: vec![],
        });
        assert!(rights.reply(&root).is_ok());
        root.thread = Some(id("m0"));
        assert_eq!(rights.reply(&root), Err(Refusal::IsReply));
    }

    #[test]
    fn everyone_is_called_in_channels_only() {
        let mira = id("mira");
        let all = [Permission::Administrator];
        assert!(rights(&channel(ChannelKind::Text, &all), &mira).mention_everyone(false));
        assert!(!rights(&channel(ChannelKind::Text, &all), &mira).mention_everyone(true));
        assert!(!rights(&channel(ChannelKind::GroupDm, &all), &mira).mention_everyone(false));
        assert!(!rights(&channel(ChannelKind::Text, &MEMBER), &mira).mention_everyone(false));
    }
}
