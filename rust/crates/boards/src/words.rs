//! What a person reads or hears, where every client says the same.

use aulora_api::board::{Board, CardSummary, GithubTarget, MAX_FILES, github_link};
use aulora_client_board::{Live, Refusal};

use crate::{BoardSpot, Spot};

pub(crate) const BOARD_GONE: &str =
    "This board isn’t here any more. It was deleted, or you can’t see it now.";
/// Beside a card that takes no more of the files that somebody chose for it.
pub fn too_many_files() -> String {
    format!("A card can have up to {MAX_FILES} files, so not all of them were added.")
}

pub(crate) const CARD_GONE: &str = "This card isn’t here any more.";
pub(crate) const COLUMN_GONE: &str = "Its column isn’t there any more.";
pub(crate) const LABEL_GONE: &str = "Its label isn’t there any more.";
pub(crate) const LINE_GONE: &str = "Somebody has removed this line.";
pub(crate) const COMMENT_GONE: &str = "The comment is deleted.";
pub(crate) const STRAYED: &str = "Something that you wrote has lost its place. You find it on the board under “What didn’t get in”.";
/// The app ended before the outbox had it, or just after that.
pub(crate) const ENDED: &str =
    "Aulora was closed before this was sent. Look first whether it is there already.";
pub(crate) const NO_BOARDS: &str = "You can’t see any boards.";
pub(crate) const UNKNOWN: &str =
    "Aulora doesn’t know yet what you may do here. That needs a connection first.";
pub(crate) const NOT_HERE: &str = "This card hasn’t arrived yet. Try again in a moment.";
pub(crate) const CONTESTED: &str =
    "Someone else changed this at the same moment. You see theirs now.";
pub(crate) const BUSY: &str = "Others are changing this right now. Try again.";
pub(crate) const UNSAVED: &str = "This wasn’t saved. Try again.";
pub(crate) const UNREAD: &str = "This device can’t read what you wrote on a board and haven’t saved. It is still there, and Aulora tries again.";
pub(crate) const NOT_KEPT: &str =
    "This device can’t keep what you write. Save it before you close Aulora.";
pub(crate) const FULL: &str = "That column is full.";
pub(crate) const NO_FURTHER: &str = "It can’t go any further that way.";
pub(crate) const NOT_A_LINK: &str =
    "Use the address of a repository, an issue or a pull request on github.com.";

/// Beside a small field, such as a date: somebody else has put this there while someone typed.
/// Whoever saves after that has seen it.
pub fn meanwhile(now: &str) -> String {
    let now = match now {
        "" => "This was emptied meanwhile.".to_owned(),
        now => format!("This was changed to {now} meanwhile."),
    };
    format!("{now} Save yours to put it in its place.")
}

/// Why someone can't do this now.
pub fn refusal(why: Refusal) -> &'static str {
    match why {
        Refusal::Timeout(_) => "You’re in a timeout, so you can only look for now.",
        Refusal::NotAllowed => "Your roles don’t allow this.",
        Refusal::Archived => "This is archived. Restore it to change it.",
        Refusal::Damaged => "This can’t be read, so nothing may be written over it.",
    }
}

/// `acme/app #12`, or the address if it is none of these.
pub fn github_name(url: &str) -> String {
    let Some(link) = github_link(url) else {
        return url.to_owned();
    };
    match link.target {
        GithubTarget::Repository => link.repository.to_owned(),
        GithubTarget::Issue(number) => format!("{} #{number}", link.repository),
        GithubTarget::Pull(number) => format!("{} pull request #{number}", link.repository),
    }
}

/// The title of a card, also of one that can't be read.
pub(crate) fn title(card: &CardSummary) -> &str {
    if card.damaged {
        "A card that can’t be read"
    } else {
        &card.title
    }
}

/// Where a card is now, for whoever can't see it move.
pub(crate) fn place(live: &Live, card: &aulora_api::Id) -> Option<String> {
    live.board().columns.iter().find_map(|column| {
        let held = live.column(&column.id);
        let at = held.iter().position(|own| own.id == *card)?;
        let title = title(held[at]);
        let (at, all) = (at + 1, held.len());
        Some(format!("{title}: {}, {at} of {all}", column.name))
    })
}

/// What a text of a card was going to be.
pub(crate) fn of_card(spot: &Spot, title: Option<&str>) -> String {
    let what = match spot {
        Spot::Title => "Title",
        Spot::Notes => "Description",
        Spot::Comment => "Comment",
        Spot::EditComment(_) => "Edited comment",
        Spot::Item(_) | Spot::NewItem => "Line of the checklist",
    };
    match title.filter(|title| !title.trim().is_empty()) {
        Some(title) => format!("{what} on “{title}”"),
        None => format!("{what} on a card"),
    }
}

pub(crate) fn of_board(spot: &BoardSpot, board: Option<&Board>) -> String {
    let what = match spot {
        BoardSpot::NewCard(_) => "New card",
        BoardSpot::Name => "Name of the board",
        BoardSpot::Description => "What the board is for",
        BoardSpot::Column(_) | BoardSpot::NewColumn => "Name of a column",
        BoardSpot::Label(_) | BoardSpot::NewLabel => "Name of a label",
    };
    match board.filter(|board| !board.name.is_empty()) {
        Some(board) => format!("{what} on “{}”", board.name),
        None => what.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_github_has_a_short_name() {
        for (url, name) in [
            ("https://github.com/acme/app", "acme/app"),
            ("https://github.com/acme/app/issues/12", "acme/app #12"),
            (
                "https://github.com/acme/app/pull/7",
                "acme/app pull request #7",
            ),
            ("https://example.org/a", "https://example.org/a"),
        ] {
            assert_eq!(github_name(url), name);
        }
    }
}
