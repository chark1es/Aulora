//! Words on their way to the server: new cards and comments. They go through the outbox that
//! messages use, so that neither a crash nor a day without a connection costs any of them.
//! They stand where they will be until the server has them.

use aulora_api::{
    Command, Id,
    board::{AddComment, CreateCard, github_link},
};
use aulora_client_chat::outbox::{Posted, Posting};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    BoardSpot, Boards, NewCard, NewComment, Now, Out, Rescued, Say, Spot, Want, board_stream,
    cabinet::Words, words,
};

/// What to do with the outbox, for [`Want::Post`]. It is the one of the account's messages.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "each goes on at once, so nobody ever holds many of them"
)]
pub enum Post {
    /// Store this and send it. Tell [`Boards::written`] what came of storing it.
    New(Posting),
    /// Try this one again that the server refused, as a new one.
    Again(Id),
    /// Forget it.
    GiveUp(Id),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum What {
    Card(CreateCard),
    Comment(AddComment),
}

/// One of them.
#[derive(Clone, Debug)]
pub(crate) struct Mail {
    /// Names it until the app ends.
    number: u64,
    /// In the outbox.
    id: Id,
    board: Id,
    what: What,
    /// The outbox has it. Then it is done once it is no longer in there.
    stored: bool,
    problem: Option<String>,
    /// The number of the one that this takes the place of, once the outbox has it.
    replaces: Option<u64>,
}

/// How the store keeps one that the outbox doesn't have.
#[derive(Serialize, Deserialize)]
struct Loose {
    id: Id,
    what: What,
}

impl Mail {
    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    pub(crate) fn what(&self) -> &What {
        &self.what
    }

    /// Why it didn't get in.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub(crate) fn board(&self) -> &Id {
        &self.board
    }

    fn on(&self, card: &Id) -> bool {
        matches!(&self.what, What::Comment(comment) if comment.card == *card)
    }

    /// What it says, for as long as only this has it and not the outbox.
    pub(crate) fn loose(&self) -> Option<(&Id, &str)> {
        let text = match &self.what {
            What::Card(card) => &card.title,
            What::Comment(comment) => &comment.body,
        };
        (!self.stored).then_some((&self.id, text.as_str()))
    }

    fn posting(&self) -> Option<Posting> {
        fn args<C: Command>(command: &C) -> Option<(&'static str, serde_json::Value)> {
            Some((C::NAME, serde_json::to_value(command).ok()?))
        }
        let (name, args) = match &self.what {
            What::Card(command) => args(command),
            What::Comment(command) => args(command),
        }?;
        Some(Posting {
            id: self.id.clone(),
            // It goes with the access to the board.
            stream: board_stream(&self.board),
            name: name.to_owned(),
            args,
            draft: None,
            words: None,
            keeps: None,
        })
    }
}

/// What one of the outbox is, if it is about boards.
fn read(posted: &Posted) -> Option<(Id, What)> {
    fn args<C: Command + DeserializeOwned>(posted: &Posted) -> Option<C> {
        let own = posted.name == C::NAME;
        own.then(|| serde_json::from_value(posted.args.clone()).ok())?
    }
    let board = Id::new(posted.stream.strip_prefix("board:")?)?;
    let card = args::<CreateCard>(posted).map(What::Card);
    let what = card.or_else(|| args::<AddComment>(posted).map(What::Comment))?;
    Some((board, what))
}

/// What somebody wrote for a new card.
fn written(card: &CreateCard) -> String {
    let link = card.github_link.as_ref();
    link.unwrap_or(&card.title).clone()
}

impl Boards {
    fn post(&mut self, board: Id, what: What, replaces: Option<u64>) -> Result<(), String> {
        let id = self.fresh_id()?;
        let mail = Mail {
            number: self.number(),
            id,
            board,
            what,
            stored: false,
            problem: None,
            replaces,
        };
        let posting = mail.posting().ok_or(words::UNSAVED)?;
        let board = mail.board.clone();
        self.mail.push(mail);
        // The field is empty from now on. So this has it until the outbox does.
        self.keep_loose(&board);
        self.out.wants.push(Want::Post(Post::New(posting)));
        self.deliver();
        Ok(())
    }

    /// Writes down what the outbox of this board doesn't have.
    fn keep_loose(&mut self, board: &Id) {
        // What another one takes the place of is still there.
        let loose = |mail: &&Mail| mail.board == *board && !mail.stored && mail.replaces.is_none();
        let loose = self.mail.iter().filter(loose).map(|mail| Loose {
            id: mail.id.clone(),
            what: mail.what.clone(),
        });
        let loose: Vec<Loose> = loose.collect();
        let text = if loose.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&loose).unwrap_or_default()
        };
        if self.left_of(board, &Words::Mail) != text {
            self.keep_words(board.clone(), Words::Mail, text);
        }
    }

    /// An earlier start left this. Nobody knows whether the outbox had it, unless it is there.
    pub(crate) fn found_loose(&mut self, board: &Id, kept: &str) {
        let found: Vec<Loose> = serde_json::from_str(kept).unwrap_or_default();
        for Loose { id, what } in found {
            if self.mail.iter().any(|mail| mail.id == id) {
                continue;
            }
            let mail = Mail {
                number: self.number(),
                id,
                board: board.clone(),
                what,
                stored: false,
                problem: Some(words::ENDED.to_owned()),
                replaces: None,
            };
            self.mail.push(mail);
        }
        self.keep_loose(board);
        self.deliver();
    }

    /// Puts a new card at the end of a column.
    pub(crate) fn post_card(
        &mut self,
        board: &Id,
        column: &str,
        title: &str,
        replaces: Option<u64>,
    ) -> Result<(), String> {
        // An address of GitHub becomes a card that points there.
        let link = github_link(title).map(|_| title.to_owned());
        let command = CreateCard {
            board: board.clone(),
            column: column.to_owned(),
            title: words::github_name(title),
            github_link: link,
        };
        self.post(board.clone(), What::Card(command), replaces)
    }

    pub(crate) fn post_comment(&mut self, board: Id, comment: AddComment) -> Result<(), String> {
        self.post(board, What::Comment(comment), None)
    }

    /// What came of storing a [`Post::New`], by the ID of its posting.
    pub fn written(&mut self, id: &Id, result: Result<(), String>, now: Now) -> Out {
        if let Some(at) = self.mail.iter().position(|mail| mail.id == *id) {
            let own = &mut self.mail[at];
            match (result, own.replaces.take()) {
                (Ok(()), old) => {
                    own.stored = true;
                    if let Some(old) = old {
                        self.throw_away(old);
                    }
                }
                // The other one is still there, so this one has cost nobody anything.
                (Err(why), Some(_)) => {
                    self.mail.remove(at);
                    self.out.tell(why);
                }
                (Err(why), None) => {
                    own.problem = Some(why);
                    let mail = own.clone();
                    self.refused(&mail);
                }
            }
            self.keep_all_loose();
            self.deliver();
        }
        self.finish(now)
    }

    fn keep_all_loose(&mut self) {
        let left = self.left_words();
        let left = left.filter(|(_, of, _)| **of == Words::Mail);
        let left = left.map(|(board, ..)| board.clone());
        for board in left.collect::<Vec<Id>>() {
            self.keep_loose(&board);
        }
    }

    /// Everything that the outbox of this account has now, also what isn't about boards. Call
    /// it once after a start, and whenever that has changed.
    pub fn posted(&mut self, all: &[Posted], now: Now) -> Out {
        let there = |mail: &Mail| all.iter().any(|posted| posted.id == mail.id);
        // The server has it, or nobody wants it any more.
        self.mail.retain(|mail| !mail.stored || there(mail));
        self.given_up
            .retain(|id| all.iter().any(|posted| posted.id == *id));
        let mut old = vec![];
        for posted in all {
            if self.given_up.contains(&posted.id) {
                continue;
            }
            if let Some(mail) = self.mail.iter_mut().find(|mail| mail.id == posted.id) {
                mail.stored = true;
                old.extend(mail.replaces.take());
                let fails = mail.problem.is_none() && posted.failed.is_some();
                mail.problem.clone_from(&posted.failed);
                let mail = mail.clone();
                if fails {
                    self.refused(&mail);
                }
            } else if let Some((board, what)) = read(posted) {
                // From before a restart, or tried again.
                let mail = Mail {
                    number: self.number(),
                    id: posted.id.clone(),
                    board,
                    what,
                    stored: true,
                    problem: posted.failed.clone(),
                    replaces: None,
                };
                self.mail.push(mail);
            }
        }
        for old in old {
            self.throw_away(old);
        }
        self.keep_all_loose();
        self.deliver();
        self.finish(now)
    }

    /// Whether another one is on its way in the place of this one.
    pub(crate) fn is_replaced(&self, mail: &Mail) -> bool {
        self.mail
            .iter()
            .any(|own| own.replaces == Some(mail.number))
    }

    /// The server doesn't take it. Where nobody sees that, it has to be said.
    fn refused(&mut self, mail: &Mail) {
        let shown = match &mail.what {
            What::Card(_) => self.boards.contains_key(&mail.board),
            What::Comment(comment) => {
                let sheet = self.cards.get(&comment.card);
                sheet.is_some_and(|sheet| !sheet.fresh.is_gone())
            }
        };
        if let Some(why) = mail.problem.as_ref().filter(|_| !shown) {
            let what = self.described(mail).what;
            self.out.tell(format!("{what} wasn’t saved. {why}"));
        }
    }

    /// Sends a new card or a comment once more that the server didn't take.
    pub fn send_again(&mut self, number: u64, now: Now) -> Out {
        let failed = |mail: &&mut Mail| mail.number == number && mail.problem.is_some();
        if let Some(mail) = self.mail.iter_mut().find(failed) {
            mail.problem = None;
            // The outbox gives it another ID, and the next list has that one.
            let post = if mail.stored {
                Some(Post::Again(mail.id.clone()))
            } else {
                mail.posting().map(Post::New)
            };
            self.out.wants.extend(post.map(Want::Post));
            self.deliver();
        }
        self.finish(now)
    }

    /// Throws such a card or comment away.
    pub fn give_up(&mut self, number: u64, now: Now) -> Out {
        let failed = |mail: &Mail| mail.number == number && mail.problem.is_some();
        if self.mail.iter().any(failed) {
            self.throw_away(number);
            self.keep_all_loose();
            self.deliver();
        }
        self.finish(now)
    }

    fn throw_away(&mut self, number: u64) {
        let own = self.mail.iter().position(|mail| mail.number == number);
        let Some(mail) = own.map(|at| self.mail.remove(at)) else {
            return;
        };
        if mail.stored {
            self.given_up.insert(mail.id.clone());
            self.out.wants.push(Want::Post(Post::GiveUp(mail.id)));
        }
        self.out.say(Say::Board(mail.board));
    }

    pub(crate) fn described(&self, mail: &Mail) -> Rescued {
        match &mail.what {
            What::Card(card) => {
                let board = self.boards.get(&mail.board).and_then(|open| open.board());
                let spot = BoardSpot::NewCard(card.column.clone());
                Rescued {
                    what: words::of_board(&spot, board),
                    text: written(card),
                }
            }
            What::Comment(comment) => {
                let open = self.boards.get(&mail.board);
                let summary = open.and_then(|open| open.card(&comment.card));
                let title = summary.map(|card| card.title.as_str());
                Rescued {
                    what: words::of_card(&Spot::Comment, title),
                    text: comment.body.clone(),
                }
            }
        }
    }

    /// The words of these are for nobody any more. They are offered for copying, once.
    fn hand_back(&mut self, which: impl Fn(&Mail) -> bool) {
        let (gone, stay) = std::mem::take(&mut self.mail)
            .into_iter()
            .partition::<Vec<_>, _>(which);
        self.mail = stay;
        let words = gone.iter().map(|mail| self.described(mail)).collect();
        self.rescue(words);
        let ids = gone.into_iter().filter(|mail| mail.stored);
        let posts = ids.map(|mail| Want::Post(Post::GiveUp(mail.id)));
        self.out.wants.extend(posts);
        self.deliver();
    }

    pub(crate) fn hand_back_board(&mut self, board: &Id) {
        self.hand_back(|mail| mail.board == *board);
    }

    /// Whether something isn't on this device yet, and would be lost with the app.
    pub(crate) fn has_loose_mail(&self) -> bool {
        self.mail
            .iter()
            .any(|mail| !mail.stored && mail.problem.is_none())
    }

    /// Shows everything where it will be.
    pub(crate) fn deliver(&mut self) {
        for (board, open) in &mut self.boards {
            let own = self.mail.iter().filter(|mail| mail.board == *board);
            let making = own.filter_map(|mail| match &mail.what {
                What::Card(card) => Some(NewCard {
                    number: mail.number,
                    column: card.column.clone(),
                    title: card.title.clone(),
                    text: written(card),
                    problem: mail.problem.clone(),
                }),
                What::Comment(_) => None,
            });
            let making: Vec<NewCard> = making.collect();
            if open.making != making {
                open.making = making;
                self.out.say(Say::Board(board.clone()));
            }
        }
        for (card, sheet) in &mut self.cards {
            let own = self.mail.iter().filter(|mail| mail.on(card));
            let coming = own.filter_map(|mail| match &mail.what {
                What::Comment(comment) => Some(NewComment {
                    number: mail.number,
                    text: comment.body.clone(),
                    problem: mail.problem.clone(),
                }),
                What::Card(_) => None,
            });
            let coming: Vec<NewComment> = coming.collect();
            if sheet.coming != coming {
                sheet.coming = coming;
                self.out.say(Say::Card(card.clone()));
            }
        }
    }
}
