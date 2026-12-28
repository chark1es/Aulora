//! A text that someone writes for a card or a board, on a screen of its own. What others do
//! to the same text meanwhile comes in around the caret, and only what both changed in the
//! same place needs a decision.

use std::ops::Range;

use aulora_account::{Account, Do, Now};
use aulora_api::board::{MAX_COMMENT, MAX_NOTES};
use aulora_boards::{BoardSpot, Form, FormState, Spot};
use aulora_client_chat::{
    mentions::{complete, offers, token},
    text::to_utf16,
};
use aulora_conversation::nameable;

use super::{Act, List, Pane, Seen, Text, action, desks::Desk, listed, words};
use crate::{
    Client, Numbers,
    input::{Fill, Held},
    naming::Offer,
    view::{Button, View},
};

/// Names the text of a screen: the account, and what it is for.
pub type Page = (u64, Text);

/// What the screen of a text shows now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paper {
    /// What the field is called.
    pub label: &'static str,
    /// Put this into the field. Nothing while it has the right text.
    pub fill: Option<Fill>,
    /// It has several lines, and a new one doesn't save it.
    pub is_long: bool,
    /// Only digits are of use.
    pub is_number: bool,
    /// Nobody may write here any more, but it can be copied.
    pub is_locked: bool,
    /// How far it is, and whether it needs this person.
    pub state: Option<(String, bool)>,
    /// What somebody else wrote in the same place. Show it whole.
    pub theirs: Option<String>,
    pub buttons: Vec<Button>,
    /// Names for what someone is typing. [`Client::name_in_text`] takes one.
    pub offers: Vec<Offer>,
}

impl Text {
    fn label(&self) -> &'static str {
        match self {
            Self::Card(_, spot) => match spot {
                Spot::Title => "Title",
                Spot::Notes => "Description",
                Spot::Comment | Spot::EditComment(_) => "Comment",
                Spot::Item(_) | Spot::NewItem => "Line of the checklist",
            },
            Self::Board(_, spot) => match spot {
                BoardSpot::NewCard(_) => "Title of the new card",
                BoardSpot::Name => "Name",
                BoardSpot::Description => "Description",
                BoardSpot::Column(_) | BoardSpot::NewColumn => "Name of the column",
                BoardSpot::Label(_) | BoardSpot::NewLabel => "Name of the label",
            },
            Self::Link(_) => "Address on github.com",
            Self::Estimate(_) => "Estimate in minutes",
            Self::Limit(..) => "Most cards at once",
            Self::Filter(_) => "Part of the title",
            Self::NewBoard => "Name of the board",
        }
    }

    fn is_long(&self) -> bool {
        matches!(
            self,
            Self::Card(_, Spot::Notes | Spot::Comment | Spot::EditComment(_))
                | Self::Board(_, BoardSpot::Description)
        )
    }

    fn most(&self) -> Option<usize> {
        match self {
            Self::Card(_, Spot::Notes) => Some(MAX_NOTES),
            Self::Card(_, Spot::Comment | Spot::EditComment(_)) => Some(MAX_COMMENT),
            _ => None,
        }
    }

    fn save(&self) -> &'static str {
        match self {
            Self::Card(_, Spot::Comment) => "Send",
            Self::Card(_, Spot::NewItem)
            | Self::Link(_)
            | Self::Board(_, BoardSpot::NewCard(_) | BoardSpot::NewColumn | BoardSpot::NewLabel) => {
                "Add"
            }
            Self::NewBoard => "Create",
            Self::Filter(_) => "Show",
            _ => "Save",
        }
    }
}

impl Desk {
    pub fn form(&self, text: &Text) -> Option<&Form> {
        match text {
            Text::Card(card, spot) => self.boards().card(card)?.form(spot),
            Text::Board(board, spot) => self.boards().board(board)?.form(spot),
            _ => None,
        }
    }

    /// The text as it is known here: what someone wrote so far, or else what is set.
    pub fn text(&self, text: &Text) -> String {
        if let Some(own) = self.own.get(text) {
            return own.clone();
        }
        let card = |id| {
            let mut open = self.boards().list().iter();
            open.find_map(|board| self.boards().board(&board.id)?.card(id))
        };
        match text {
            Text::Card(id, spot) => {
                let sheet = self.boards().card(id);
                sheet
                    .map(|sheet| sheet.text(spot))
                    .unwrap_or_default()
                    .into()
            }
            Text::Board(id, spot) => {
                let open = self.boards().board(id);
                open.map(|open| open.text(spot)).unwrap_or_default().into()
            }
            Text::Estimate(id) => {
                let minutes = card(id).and_then(|card| card.estimate_minutes);
                minutes.map_or(String::new(), |minutes| minutes.round().to_string())
            }
            Text::Limit(id, column) => {
                let board = self.boards().board(id).and_then(|open| open.board());
                let columns = board.map(|board| board.columns.iter());
                let own = columns.and_then(|mut all| all.find(|own| own.id == *column));
                let limit = own.and_then(|own| own.wip_limit);
                limit.map_or(String::new(), |limit| limit.to_string())
            }
            Text::Filter(id) => {
                let looking = self.looking.get(id);
                looking.map_or(String::new(), |looking| looking.filter.text.clone())
            }
            Text::Link(_) | Text::NewBoard => String::new(),
        }
    }
}

impl Seen<'_> {
    pub(super) fn may_write(&self, text: &Text) -> bool {
        match text {
            Text::Card(card, Spot::Comment) => {
                self.may_card(card, |rights, card| rights.comment(card))
            }
            Text::Card(card, Spot::EditComment(id)) => {
                let sheet = self.boards.card(card);
                let mut comments = sheet.map(|sheet| sheet.comments().iter());
                let own = comments
                    .as_mut()
                    .and_then(|all| all.find(|own| own.id == *id));
                own.is_some_and(|own| {
                    self.may_card(card, |rights, card| rights.change_comment(own, card))
                })
            }
            Text::Card(card, _) | Text::Link(card) | Text::Estimate(card) => self.may_edit(card),
            Text::Board(board, BoardSpot::NewCard(_)) => self.may(board, |rights| rights.arrange()),
            Text::Board(board, _) | Text::Limit(board, _) => {
                self.may(board, |rights| rights.change_board())
            }
            Text::Filter(_) => true,
            Text::NewBoard => self.boards.may_create(self.now).is_ok(),
        }
    }

    pub(super) fn write_view(&self, text: &Text) -> View {
        let title = match text {
            Text::Card(card, _) | Text::Link(card) | Text::Estimate(card) => self.title(card),
            Text::Board(board, _) | Text::Limit(board, _) | Text::Filter(board) => {
                let found = self.boards.listed(board);
                found.map_or("Board".into(), |board| board.name.clone())
            }
            Text::NewBoard => "New board".into(),
        };
        let mut view = listed(title, None, vec![]);
        view.shape.is_list = false;
        view.shape.page = Some((self.account, text.clone()));
        view
    }

    /// A new board: its name, and below that who can see it.
    pub(super) fn new_view(&self, numbers: &mut Numbers, account: &Account, desk: &Desk) -> View {
        let mut view = self.write_view(&Text::NewBoard);
        let mut list = List::new(account, numbers, &Pane::New);
        for (key, words, detail, private) in [
            ("open", "Everyone who may see boards", "", false),
            (
                "private",
                "Only chosen people",
                "You choose them afterwards",
                true,
            ),
        ] {
            let row = list.tap(key, words, detail, Act::NewPrivate(private), "Choose");
            row.check = Some(desk.is_private == private);
        }
        view.rows = list.rows;
        view
    }

    /// Instead of something that isn't here, or not any more.
    pub(super) fn nothing(&self, pane: &Pane) -> View {
        let board = pane.board().and_then(|board| self.boards.board(board));
        let card = pane.card().and_then(|card| self.boards.card(card));
        let fresh = board
            .map(|open| open.fresh())
            .or(card.map(|own| own.fresh()));
        let why = fresh
            .and_then(|fresh| words::freshness(fresh, self.is_online(), self.now.server))
            .unwrap_or_else(|| "Loading…".into());
        let title = if pane.card().is_some() {
            "Card"
        } else {
            "Board"
        };
        listed(title, Some(why), vec![])
    }
}

impl Client {
    /// What the screen of a text shows. Nothing if the account is gone.
    pub fn paper(&self, page: &Page) -> Option<Paper> {
        let (account, text) = page;
        let (seen, _, desk) = self.seen_boards(*account)?;
        let known = desk.text(text);
        let form = desk.form(text);
        let held = desk.held.as_ref().filter(|(own, _)| own == text);
        let fill = match held {
            Some((_, held)) => held.fill(&known),
            None => Held::default().fill(&known),
        };
        let contested = form.is_some_and(|form| form.state == FormState::Contested);
        let theirs = contested.then(|| match text {
            Text::Card(card, spot) => seen.boards.card(card)?.saved(spot).map(str::to_owned),
            Text::Board(board, spot) => seen.boards.board(board)?.saved(spot).map(str::to_owned),
            _ => None,
        });
        let over = text
            .most()
            .and_then(|most| known.chars().count().checked_sub(most + 1));
        let long = over.map(|over| {
            let count = words::many(over + 1, "character", "characters");
            (format!("This is {count} too long."), true)
        });
        let problem = desk.problems.get(text).map(|why| (why.clone(), true));
        let may = seen.may_write(text);
        let act = |act| action(*account, act);
        let mut buttons = vec![];
        if contested {
            buttons.push(Button::main(act(Act::Replace(text.clone())), "Use mine"));
            buttons.push(Button::other(act(Act::Discard(text.clone())), "Use theirs"));
        } else {
            if may && long.is_none() {
                buttons.push(Button::main(act(Act::Save(text.clone())), text.save()));
            }
            if form.is_some_and(|form| form.state != FormState::Saving) {
                buttons.push(Button::other(act(Act::Discard(text.clone())), "Discard"));
            }
            if !may && !known.is_empty() {
                buttons.push(Button::other(act(Act::Copy(known.clone())), "Copy"));
            }
        }
        Some(Paper {
            label: text.label(),
            fill,
            is_long: text.is_long(),
            is_number: matches!(text, Text::Estimate(_) | Text::Limit(..)),
            is_locked: !may,
            state: long.or(problem).or(words::state(form)),
            theirs: theirs.flatten(),
            buttons,
            offers: self.text_offers(desk, page, seen.lists),
        })
    }

    fn text_offers(&self, desk: &Desk, page: &Page, lists: &aulora_account::Lists) -> Vec<Offer> {
        let names_people = matches!(page.1, Text::Card(_, Spot::Comment | Spot::EditComment(_)));
        let held = desk.held.as_ref().filter(|(own, _)| *own == page.1);
        let Some((_, held)) = held.filter(|_| names_people) else {
            return vec![];
        };
        let (known, chosen) = (desk.text(&page.1), held.chosen());
        if !chosen.is_empty() {
            return vec![];
        }
        let Some(token) = token(&known, chosen.start).filter(|token| token.mark == '@') else {
            return vec![];
        };
        // The server leaves out whoever can't see the board.
        let mut names = nameable(lists, None, false);
        names.roles.clear();
        let offers = offers(&names, &token).into_iter();
        let offers = offers.map(|one| Offer {
            name: format!("@{}", one.name),
            kind: one.kind,
        });
        offers.collect()
    }

    /// The field has this text now, because someone typed it or because of [`Paper::fill`],
    /// and this is selected in it, in UTF-16 units.
    pub fn write_text(
        &mut self,
        (account, text): &Page,
        typed: String,
        chosen: Range<usize>,
        is_composing: bool,
        now: Now,
    ) -> Vec<Do> {
        let Some(desk) = self.sections.board.get_mut(*account) else {
            return vec![];
        };
        let known = desk.text(text);
        if desk.held.as_ref().is_none_or(|(own, _)| own != text) {
            desk.held = Some((text.clone(), Held::default()));
        }
        let Some((_, held)) = &mut desk.held else {
            return vec![];
        };
        let both = held.wrote(typed, chosen, is_composing, &known);
        if both == known {
            return vec![];
        }
        self.put_text(*account, text, both, now)
    }

    /// Only the caret or the selection moved.
    pub fn choose_in_text(&mut self, (account, text): &Page, chosen: Range<usize>) {
        let desk = self.sections.board.get_mut(*account);
        let held = desk.and_then(|desk| desk.held.as_mut());
        if let Some((_, held)) = held.filter(|(own, _)| own == text) {
            held.chose(chosen);
        }
    }

    fn put_text(&mut self, account: u64, text: &Text, words: String, now: Now) -> Vec<Do> {
        self.now = now;
        let mut out = match text {
            Text::Card(card, spot) => self.with_boards(account, now, |boards, now| {
                boards.write(card, spot, words, now)
            }),
            Text::Board(board, spot) => self.with_boards(account, now, |boards, now| {
                boards.write_board(board, spot, words, now)
            }),
            _ => {
                if let Some(desk) = self.sections.board.get_mut(account) {
                    desk.problems.remove(text);
                    desk.own.insert(text.clone(), words);
                }
                vec![]
            }
        };
        self.settled(&mut out, now);
        out
    }

    /// Someone chose one of [`Paper::offers`].
    pub fn name_in_text(&mut self, page: &Page, offer: &str, now: Now) -> Vec<Do> {
        let (account, text) = page;
        let desk = self.sections.board.get(*account);
        let found = desk.and_then(|desk| {
            let (_, held) = desk.held.as_ref().filter(|(own, _)| own == text)?;
            let (known, caret) = (desk.text(text), held.chosen().start);
            let token = token(&known, caret)?;
            Some(complete(
                &known,
                caret,
                &token,
                offer.trim_start_matches('@'),
            ))
        });
        let Some((words, caret)) = found else {
            return vec![];
        };
        // The fill that follows puts the caret behind the name.
        let caret = to_utf16(&words, caret);
        if let Some(desk) = self.sections.board.get_mut(*account)
            && let Some((_, held)) = &mut desk.held
        {
            held.goes_to(words.clone(), caret);
        }
        self.put_text(*account, text, words, now)
    }
}
