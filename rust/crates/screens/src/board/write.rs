//! A text that someone writes for a card or a board, on a screen of its own. What others do
//! to the same text meanwhile comes in around the caret, and only what both changed in the
//! same place needs a decision.

use aulora_account::Account;
use aulora_api::board::{MAX_COMMENT, MAX_NOTES};
use aulora_boards::{BoardSpot, Form, FormState, Spot};
use aulora_client_chat::{
    mentions::{complete, offers, token},
    text::to_utf16,
};
use aulora_conversation::nameable;

use super::{Act, List, Pane, Seen, Text, action, desks::Desk, listed, one, words};
use crate::{
    Numbers,
    input::{Held, one_line},
    naming::Offer,
    paper::{Field, Page, Paper, Typing},
    view::{Button, View},
};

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
        self.own
            .get(text)
            .cloned()
            .unwrap_or_else(|| self.set(text))
    }

    /// What is set there, whatever someone wrote. For a text of a card or a board that is with
    /// it, because those know by themselves what they began from.
    pub fn set(&self, text: &Text) -> String {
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
        view.shape.paper = Some((self.account, Paper::Board(text.clone())));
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
                "And whoever manages boards. You choose them afterwards",
                true,
            ),
        ] {
            let row = list.tap(key, words, detail, Act::NewPrivate(private), "Choose");
            one(row, desk.is_private == private);
        }
        view.rows = list.rows();
        view
    }

    /// Instead of something that isn't here, or not any more.
    pub(super) fn nothing(&self, pane: &Pane) -> View {
        let board = pane.board().and_then(|board| self.boards.board(board));
        let card = pane.card().and_then(|card| self.boards.card(card));
        let fresh = board
            .map(|open| (open.fresh(), open.is_reading()))
            .or(card.map(|own| (own.fresh(), own.is_reading())));
        let why = fresh
            .and_then(|(fresh, is_reading)| {
                let is_coming = self.is_online() || is_reading;
                words::freshness(fresh, is_coming, self.now.server)
            })
            .unwrap_or_else(|| "Loading…".into());
        let title = if pane.card().is_some() {
            "Card"
        } else {
            "Board"
        };
        listed(title, Some(why), vec![])
    }
}

impl Seen<'_> {
    pub(super) fn page(&self, desk: &Desk, text: &Text) -> Page {
        let account = self.account;
        let known = desk.text(text);
        let form = desk.form(text);
        let held = desk.held.as_ref().filter(|(own, _)| own == text);
        let fill = match held {
            Some((_, held)) => held.fill(&known),
            None => Held::default().fill(&known),
        };
        let contested = form.is_some_and(|form| form.state == FormState::Contested);
        let is_earlier = form.is_some_and(|form| form.state == FormState::Earlier);
        let earlier = form.filter(|_| is_earlier);
        let earlier = earlier.and_then(|form| Some(form.earlier.first()?.text.as_str()));
        let theirs = match text {
            Text::Card(card, spot) if contested => {
                let sheet = self.boards.card(card);
                sheet.and_then(|sheet| sheet.saved(spot))
            }
            Text::Board(board, spot) if contested => {
                let open = self.boards.board(board);
                open.and_then(|open| open.saved(spot))
            }
            _ => earlier,
        };
        let count = known.chars().count();
        let over = text.most().map_or(0, |most| count.saturating_sub(most));
        let long = (over > 0).then(|| {
            let over = words::many(over, "character", "characters");
            (format!("This is {over} too long."), true)
        });
        let problem = desk.problems.get(text).map(|why| (why.clone(), true));
        let may = self.may_write(text);
        let act = |act| action(account, act);
        let mut buttons = vec![];
        if contested || is_earlier {
            let (mine, other) = if is_earlier {
                ("Save this one", "Use the earlier one")
            } else {
                ("Use mine", "Use theirs")
            };
            buttons.push(Button::other(act(Act::Replace(text.clone())), mine));
            buttons.push(Button::other(act(Act::Discard(text.clone())), other));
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
        Page {
            fields: vec![Field {
                label: text.label(),
                fill,
                is_long: text.is_long(),
                is_number: matches!(text, Text::Estimate(_) | Text::Limit(..)),
                is_locked: !may,
                state: long.or(problem).or(words::state(form)),
                theirs: theirs.map(str::to_owned),
                offers: self.offers(desk, text),
            }],
            buttons,
            has_marks: matches!(text, Text::Card(_, Spot::Notes)),
            starts_in: may.then_some(0),
        }
    }

    /// The people whom a comment can call while someone types a name.
    fn offers(&self, desk: &Desk, text: &Text) -> Vec<Offer> {
        let names_people = matches!(text, Text::Card(_, Spot::Comment | Spot::EditComment(_)));
        let held = desk.held.as_ref().filter(|(own, _)| own == text);
        let Some((_, held)) = held.filter(|_| names_people) else {
            return vec![];
        };
        let (known, chosen) = (desk.text(text), held.chosen());
        let found = token(&known, chosen.start).filter(|token| token.mark == '@');
        let Some(token) = found.filter(|_| chosen.is_empty()) else {
            return vec![];
        };
        // The server leaves out whoever can't see the board.
        let mut names = nameable(self.lists, None, false);
        names.roles.clear();
        let offers = offers(&names, &token).into_iter();
        offers.map(|one| Offer::named(token.mark, one)).collect()
    }
}

impl Desk {
    /// The field has this now. Returns the text to keep, if it is another one.
    pub fn wrote(&mut self, text: &Text, typing: Typing) -> Option<String> {
        let known = self.text(text);
        if self.held.as_ref().is_none_or(|(own, _)| own != text) {
            self.held = Some((text.clone(), Held::default()));
        }
        let (_, held) = self.held.as_mut()?;
        let mut both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
        if !text.is_long() {
            both = one_line(both);
        }
        (both != known).then_some(both)
    }

    /// Someone took an offered name. Returns the text with it.
    pub fn take_offer(&mut self, text: &Text, name: &str) -> Option<String> {
        let known = self.text(text);
        let (_, held) = self.held.as_mut().filter(|(own, _)| own == text)?;
        let caret = held.chosen().start;
        let token = token(&known, caret)?;
        let (words, caret) = complete(&known, caret, &token, name.trim_start_matches('@'));
        // The next fill puts the caret behind the name.
        held.goes_to(words.clone(), to_utf16(&words, caret));
        Some(words)
    }
}
