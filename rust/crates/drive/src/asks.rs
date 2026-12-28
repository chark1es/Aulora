//! Everything that is asked of the server, whatever its kind is.

use aulora_api::{
    attachments::{Discard, Finish, GetProgress, Start},
    connections::{Connections, Disconnect},
    files::{
        Action, AddGoogle, Conflicts, Content, CopyClean, CopyDrawn, CopyGoogle, Create, Decide,
        Delete, Edit, EditGoogle, GetDriveHistory, GetGoogleFiles, GetLink, GetNotices, GetPicked,
        GetTells, GetTerms, History, Import, Link, List, Move, New, Open, OpenGoogle,
        PreviewDisconnect, ReadGoogle, Readable, RefreshCopy, RemoveGoogle, Rename, Resolve,
        Restore, Save, Search, Share, Undelete, View, ViewGoogle,
    },
};
use aulora_api_client::sign_in::Request;
use aulora_client_files::save::Work;

use crate::{Asker, Changer};

macro_rules! kinds {
    ($(#[$note:meta])* $name:ident: $($kind:ident),* $(,)?) => {
        $(#[$note])*
        pub enum $name {
            $($kind($kind),)*
        }

        // What is asked can hold names and content, so only its kind is printed.
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self {
                    $(Self::$kind(_) => stringify!($kind),)*
                })
            }
        }

        $(impl From<$kind> for $name {
            fn from(one: $kind) -> Self {
                Self::$kind(one)
            }
        })*
    };
}

macro_rules! through {
    ($name:ident, $through:ident, $call:ident: $($kind:ident),* $(,)?) => {
        impl $name {
            pub fn give<T: $through>(&self, to: T) -> T::Output {
                match self {
                    $(Self::$kind(one) => to.$call(one),)*
                }
            }
        }
    };
}

kinds! {
    Question:
    Conflicts, Connections, Content, GetGoogleFiles, GetNotices, GetProgress, GetTerms, History,
    List, Open, PreviewDisconnect, Readable, Search,
}
through! {
    Question, Asker, ask:
    Conflicts, Connections, Content, GetGoogleFiles, GetNotices, GetProgress, GetTerms, History,
    List, Open, PreviewDisconnect, Readable, Search,
}

kinds! {
    Act:
    Delete, Discard, Disconnect, Finish, Move, RemoveGoogle, Rename, Share, Start, Undelete,
}
through! {
    Act, Changer, change:
    Delete, Discard, Disconnect, Finish, Move, RemoveGoogle, Rename, Share, Start, Undelete,
}

macro_rules! orders {
    ($($kind:ident),* $(,)?) => {
        kinds! {
            /// A request that is no question and no command, because it talks to the storage or to Google.
            Order: $($kind),*
        }

        impl Order {
            pub fn path(&self) -> &'static str {
                match self {
                    $(Self::$kind(_) => $kind::PATH,)*
                }
            }

            pub fn request(&self) -> Request {
                match self {
                    $(Self::$kind(one) => Request::post($kind::PATH, one),)*
                }
            }
        }
    };
}

orders! {
    AddGoogle, CopyClean, CopyDrawn, CopyGoogle, Create, Decide, Edit, EditGoogle, GetDriveHistory, GetLink,
    GetPicked, GetTells, Import, Link, New, OpenGoogle, ReadGoogle, RefreshCopy, Resolve, Restore, Save,
    View, ViewGoogle,
}

impl From<&Work> for Order {
    fn from(work: &Work) -> Self {
        match work.clone() {
            Work::Create(it) => it.into(),
            Work::New(it) => it.into(),
            Work::Save(it) => it.into(),
            Work::Restore(it) => it.into(),
            Work::Resolve(it) => it.into(),
            Work::Import(it) => it.into(),
            Work::CopyGoogle(it) => it.into(),
            Work::CopyClean(it) => it.into(),
            Work::CopyDrawn(it) => it.into(),
            Work::RefreshCopy(it) => it.into(),
        }
    }
}
