//! When a phone ticks: someone chose something, went somewhere sideways, or made or sent
//! something. Opening a page and going back stay silent, because the new page says enough. A
//! long press does too, because the system answers that itself.
//!
//! Some things tick where they happen, and only if something comes of them: a choice out of
//! several, see [`Action::Chosen`], a reaction, a message that leaves, another column of a board,
//! the text of a card or a board, the name of a note, and the way to the members of a
//! conversation.

use crate::{
    account, board, calling, channels, chat::Does, drive, notes, people, services, setting,
    view::Action,
};

pub(crate) fn is_felt(action: &Action) -> bool {
    match action {
        Action::SearchIn(..) => true,
        Action::Message(_, _, does) => matches!(does, Does::GoTo(_)),
        // Whoever has the phone at their ear doesn't see whether they are heard now.
        Action::Call(_, act) => {
            use calling::Act;
            matches!(act, Act::Mute(_) | Act::Deafen(_) | Act::JoinMuted(_))
        }
        Action::Own(_, act) => {
            use account::Act;
            matches!(act, Act::Turn(_) | Act::Wish(_))
        }
        Action::Setting(_, act) => matches!(act, setting::Act::Save(..)),
        Action::Board(_, act) => {
            use board::Act;
            matches!(
                act,
                Act::MoveTo(..)
                    | Act::Priority(..)
                    | Act::Person(..)
                    | Act::Label(..)
                    | Act::Day(..)
                    | Act::Estimate(..)
                    | Act::Tick(..)
                    | Act::Timer(..)
                    | Act::Show(..)
                    | Act::Filter(..)
                    | Act::NewPrivate(_)
                    | Act::ColorLabel(..)
                    | Act::Private(..)
                    | Act::Member(..)
            )
        }
        Action::Notes(_, act) => {
            use notes::Act;
            matches!(
                act,
                Act::Tick(..) | Act::File(..) | Act::Tag(..) | Act::MoveFolder(..) | Act::Color(_)
            )
        }
        Action::People(_, act) => {
            use people::Act;
            matches!(
                act,
                Act::Choose(_) | Act::Start | Act::SaveNote(_) | Act::Status(_) | Act::StatusFor(_)
            )
        }
        Action::Channels(_, act) => {
            use channels::Act;
            matches!(
                act,
                Act::Mute(..)
                    | Act::Kind(_)
                    | Act::In(_)
                    | Act::NewPrivate(_)
                    | Act::Create
                    | Act::CreateCategory
                    | Act::Private(..)
                    | Act::Move(..)
                    | Act::Let(..)
                    | Act::Block(..)
                    | Act::Grant(..)
                    | Act::Color(..)
            )
        }
        Action::Services(_, act) => {
            use services::Act;
            matches!(act, Act::Set(_) | Act::Lock(..) | Act::Copy(..))
        }
        Action::Drive(_, act) => matches!(act, drive::Act::Keep(..)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use aulora_api::Id;

    use super::*;

    #[test]
    fn only_a_choice_is_felt() {
        let id = || Id::new("c").unwrap();
        for (action, felt) in [
            (Action::SearchIn(1, None), true),
            (Action::Call(1, calling::Act::Mute(true)), true),
            (Action::Notes(1, notes::Act::File(id(), None)), true),
            (Action::Notes(1, notes::Act::More), false),
            (Action::Call(1, calling::Act::Leave), false),
            (Action::OpenChannel(1, id()), false),
            (Action::Back, false),
            // These tick by themselves, and the others only if something comes of them.
            (Action::Chosen(0), false),
            (Action::OpenMembers(1, id()), false),
            (Action::Notes(1, notes::Act::Make), false),
        ] {
            assert_eq!(is_felt(&action), felt, "{action:?}");
        }
    }
}
