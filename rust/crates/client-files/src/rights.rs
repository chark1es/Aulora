//! What someone may do with a file. It decides what a client offers. The server checks
//! every request again, by the same rules.
use aulora_api::{
    Id,
    files::{File, FilePlace},
};

/// Why something isn't possible now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// They may read it, and not change it.
    ReadOnly,
    /// Only who may manage the file.
    NotManager,
    /// Only its owner takes a file out of everybody's sight.
    NotOwner,
    Deleted,
    /// It isn't deleted.
    NotDeleted,
    /// The content didn't survive a restore. A new version can be saved over it.
    Lost,
    /// Retention has removed the content of this version.
    Removed,
    /// Its name can't be opened any more, so neither can its content.
    Damaged,
    /// It is the current version already.
    Current,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::ReadOnly => "You can read this file, but not change it.",
            Self::NotManager => "Only its owner and those who manage the channel can do that.",
            Self::NotOwner => "Only its owner can make it private.",
            Self::Deleted => "This file was deleted. Bring it back first.",
            Self::NotDeleted => "This file isn't deleted.",
            Self::Lost => "The content was lost when the server was restored.",
            Self::Removed => "This version is no longer kept.",
            Self::Damaged => "This file can't be opened any more.",
            Self::Current => "This is the current version.",
        }
    }
}

pub type Allowed = Result<(), Refusal>;

/// One person and one file, as the server last described it.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    pub file: &'a File,
    pub user: &'a Id,
}

impl Rights<'_> {
    fn there(&self) -> Allowed {
        match self.file.deleted_at {
            Some(_) => Err(Refusal::Deleted),
            None => Ok(()),
        }
    }

    fn manage(&self) -> Allowed {
        self.there()?;
        self.file
            .can_manage
            .then_some(())
            .ok_or(Refusal::NotManager)
    }

    /// Show the current version, or save it to disk.
    pub fn read(&self) -> Allowed {
        self.there()?;
        if self.file.name.is_none() {
            return Err(Refusal::Damaged);
        }
        if self.file.lost {
            return Err(Refusal::Lost);
        }
        Ok(())
    }

    /// Upload a new version, make an old one current, and decide between two. Also over a
    /// current version that is lost: that is how it is put right.
    pub fn save(&self) -> Allowed {
        self.there()?;
        self.file.can_edit.then_some(()).ok_or(Refusal::ReadOnly)
    }

    /// Change what is in it.
    pub fn edit(&self) -> Allowed {
        self.read()?;
        self.save()
    }

    pub fn rename(&self) -> Allowed {
        self.manage()
    }

    /// The server also asks whether they may put files into that channel.
    pub fn move_to(&self, place: &FilePlace) -> Allowed {
        self.manage()?;
        if *place == FilePlace::Private && self.file.owner != *self.user {
            return Err(Refusal::NotOwner);
        }
        Ok(())
    }

    /// Say who may use it wherever it is.
    pub fn share(&self) -> Allowed {
        self.manage()
    }

    pub fn delete(&self) -> Allowed {
        self.manage()
    }

    pub fn undelete(&self) -> Allowed {
        if self.file.deleted_at.is_none() {
            return Err(Refusal::NotDeleted);
        }
        self.file
            .can_manage
            .then_some(())
            .ok_or(Refusal::NotManager)
    }
}

#[cfg(test)]
pub(crate) fn file(id: &str) -> File {
    File {
        id: Id::new(id).unwrap(),
        name: Some("Plan.docx".into()),
        format: aulora_api::files::Format::Docx,
        place: FilePlace::Private,
        owner: Id::new("mira").unwrap(),
        people: Vec::new(),
        revision: 1,
        size: 10,
        saved_by: Id::new("mira").unwrap(),
        saved_at: 1000,
        created_at: 1000,
        can_edit: true,
        can_manage: true,
        conflicts: 0,
        lost: false,
        deleted_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_follows_from_what_the_server_says() {
        let (mira, theo) = (Id::new("mira").unwrap(), Id::new("theo").unwrap());
        let mut own = file("a");
        let of = |file: &File, user: &Id| {
            let rights = Rights { file, user };
            (
                rights.read(),
                rights.edit(),
                rights.save(),
                rights.delete(),
                rights.undelete(),
            )
        };
        let not = Err(Refusal::NotDeleted);
        assert_eq!(of(&own, &mira), (Ok(()), Ok(()), Ok(()), Ok(()), not));
        // What is lost can't be edited, and a new version can be saved over it.
        own.lost = true;
        let lost = Err(Refusal::Lost);
        assert_eq!(of(&own, &mira), (lost, lost, Ok(()), Ok(()), not));
        own.lost = false;
        (own.can_edit, own.can_manage) = (false, false);
        let read = Err(Refusal::ReadOnly);
        let manager = Err(Refusal::NotManager);
        assert_eq!(of(&own, &theo), (Ok(()), read, read, manager, not));
        (own.can_edit, own.can_manage, own.deleted_at) = (true, true, Some(5));
        let gone = Err(Refusal::Deleted);
        assert_eq!(of(&own, &mira), (gone, gone, gone, gone, Ok(())));
    }

    #[test]
    fn only_its_owner_makes_a_file_private() {
        let (mira, theo) = (Id::new("mira").unwrap(), Id::new("theo").unwrap());
        let mut file = file("a");
        file.place = FilePlace::Channel(Id::new("c").unwrap());
        let to = |user, place: &FilePlace| Rights { file: &file, user }.move_to(place);
        assert_eq!(to(&mira, &FilePlace::Private), Ok(()));
        assert_eq!(to(&theo, &FilePlace::Private), Err(Refusal::NotOwner));
        let other = FilePlace::Channel(Id::new("d").unwrap());
        assert_eq!(to(&theo, &other), Ok(()));
    }
}
