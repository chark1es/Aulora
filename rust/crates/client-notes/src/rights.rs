//! What someone may do with notes. It decides what a client offers. The server
//! checks every request again, by the same rules.
use aulora_api::access::{Me, Permission};

/// Why something isn't possible now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// They can look, and not take part, until this time.
    Timeout(i64),
    /// Their roles don't allow it.
    NotAllowed,
}

type Allowed = Result<(), Refusal>;

/// One person at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    pub me: &'a Me,
    /// The server's time.
    pub now: i64,
}

impl Rights<'_> {
    fn need(&self, permission: Permission) -> Allowed {
        if let Some(until) = self.me.timeout_until.filter(|until| *until > self.now) {
            return Err(Refusal::Timeout(until));
        }
        let has = |permission| self.me.permissions.has(permission);
        if has(Permission::ViewNotes) && has(permission) {
            Ok(())
        } else {
            Err(Refusal::NotAllowed)
        }
    }

    /// Make notes and folders.
    pub fn create(&self) -> Allowed {
        self.need(Permission::CreateNotes)
    }

    /// Change notes, archive them and bring them back, rename and move folders,
    /// and make and change tags.
    pub fn edit(&self) -> Allowed {
        self.need(Permission::EditNotes)
    }

    /// Delete notes, empty folders and tags.
    pub fn delete(&self) -> Allowed {
        self.need(Permission::DeleteNotes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{Id, access::Permissions};

    fn person(permissions: &[Permission]) -> Me {
        Me {
            user: Id::new("mira").unwrap(),
            owner: false,
            nickname: None,
            roles: vec![],
            timeout_until: None,
            permissions: Permissions::of(permissions),
            sections: vec![],
        }
    }

    #[test]
    fn each_right_opens_what_it_does_on_the_server() {
        const NO: Allowed = Err(Refusal::NotAllowed);
        let writer = person(&[
            Permission::ViewNotes,
            Permission::CreateNotes,
            Permission::EditNotes,
        ]);
        let own = Rights {
            me: &writer,
            now: 100,
        };
        assert_eq!((own.create(), own.edit()), (Ok(()), Ok(())));
        assert_eq!(own.delete(), NO);
        // Nothing counts without seeing notes.
        let blind = person(&[Permission::EditNotes]);
        let own = Rights {
            me: &blind,
            now: 100,
        };
        assert_eq!(own.edit(), NO);
    }

    #[test]
    fn a_timeout_leaves_only_looking() {
        let mut me = person(&[Permission::ViewNotes, Permission::EditNotes]);
        me.timeout_until = Some(200);
        let mut own = Rights { me: &me, now: 100 };
        assert_eq!(own.edit(), Err(Refusal::Timeout(200)));
        own.now = 200;
        assert_eq!(own.edit(), Ok(()));
    }
}
