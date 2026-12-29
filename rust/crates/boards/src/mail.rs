//! Words on their way to the server: new cards and comments. They go through the outbox that
//! messages use, so that neither a crash nor a day without a connection costs any of them.
//! They stand where they will be until the server has them.

use aulora_api::{
    Command, Id,
    board::{AddComment, Board, CreateCard, github_link},
};
use aulora_client_chat::outbox::{Posted, Posting};
use serde::de::DeserializeOwned;

use crate::{
    BoardSpot, Boards, Fresh, NewCard, NewComment, Now, Out, Rescued, Say, Spot, Want,
    board_stream, words,
};

/// What to do with the outbox, for [`Want::Post`]. It is the one of the account's messages.
#[derive(Clone, Debug, PartialEq)]
pub enum Post {
    /// Store this and send it. Tell [`Boards::written`] what came of storing it.
    New(Posting),
    /// Try this one again that the server refused, as a new one.
    Again(Id),
    /// Forget it.
    GiveUp(Id),
}

#[derive(Clone, Debug, PartialEq)]
enum What {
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
}

impl Mail {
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

impl Boards {
    fn post(&mut self, board: Id, what: What) -> Result<(), String> {
        let id = self.fresh_id()?;
        let mail = Mail {
            number: self.number(),
            id,
            board,
            what,
            stored: false,
            problem: None,
        };
        let posting = mail.posting().ok_or(words::UNSAVED)?;
        self.out.wants.push(Want::Post(Post::New(posting)));
        self.mail.push(mail);
        self.deliver();
        Ok(())
    }

    /// Puts a new card at the end of a column.
    pub(crate) fn post_card(
        &mut self,
        board: &Id,
        column: &str,
        title: &str,
    ) -> Result<(), String> {
        // An address of GitHub becomes a card that points there.
        let link = github_link(title).map(|_| title.to_owned());
        let command = CreateCard {
            board: board.clone(),
            column: column.to_owned(),
            title: words::github_name(title),
            github_link: link,
        };
        self.post(board.clone(), What::Card(command))
    }

    pub(crate) fn post_comment(&mut self, board: Id, comment: AddComment) -> Result<(), String> {
        self.post(board, What::Comment(comment))
    }

    /// What came of storing a [`Post::New`], by the ID of its posting.
    pub fn written(&mut self, id: &Id, result: Result<(), String>, now: Now) -> Out {
        if let Some(mail) = self.mail.iter_mut().find(|mail| mail.id == *id) {
            match result {
                Ok(()) => mail.stored = true,
                Err(why) => mail.problem = Some(why),
            }
            self.deliver();
        }
        self.finish(now)
    }

    /// Everything that the outbox of this account has now, also what isn't about boards. Call
    /// it once after a start, and whenever that has changed.
    pub fn posted(&mut self, all: &[Posted], now: Now) -> Out {
        let there = |mail: &Mail| all.iter().any(|posted| posted.id == mail.id);
        // The server has it, or nobody wants it any more.
        self.mail.retain(|mail| !mail.stored || there(mail));
        for posted in all {
            if let Some(mail) = self.mail.iter_mut().find(|mail| mail.id == posted.id) {
                mail.stored = true;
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
                };
                self.mail.push(mail);
            }
        }
        self.hand_back_homeless();
        self.deliver();
        self.finish(now)
    }

    /// The server doesn't take it. Where nobody sees that, it has to be said.
    fn refused(&mut self, mail: &Mail) {
        let shown = match &mail.what {
            What::Card(_) => self.boards.contains_key(&mail.board),
            What::Comment(comment) => {
                let sheet = self.cards.get(&comment.card);
                if sheet.is_some_and(|sheet| sheet.fresh.is_gone()) {
                    // It can never stand there again.
                    self.hand_back(|own| own.id == mail.id);
                    return;
                }
                sheet.is_some()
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
        if let Some(at) = self.mail.iter().position(failed) {
            let mail = self.mail.remove(at);
            if mail.stored {
                self.out.wants.push(Want::Post(Post::GiveUp(mail.id)));
            }
            self.deliver();
        }
        self.finish(now)
    }

    fn described(&self, mail: &Mail) -> Rescued {
        match &mail.what {
            What::Card(card) => {
                let board = self.boards.get(&mail.board).and_then(|open| open.board());
                let spot = BoardSpot::NewCard(card.column.clone());
                Rescued {
                    what: words::of_board(&spot, board),
                    text: card.github_link.clone().unwrap_or(card.title.clone()),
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

    /// New cards that the server didn't take, and whose column has gone since. They would stand
    /// nowhere.
    pub(crate) fn hand_back_homeless(&mut self) {
        let is_homeless = |mail: &&Mail| {
            let What::Card(card) = &mail.what else {
                return false;
            };
            // A board from before can lack a column that is new.
            let open = self.boards.get(&mail.board);
            let open = open.filter(|open| open.fresh == Fresh::Now);
            let board = open.and_then(|open| open.board());
            let there = |board: &Board| board.columns.iter().any(|own| own.id == card.column);
            mail.problem.is_some() && board.is_some_and(|board| !there(board))
        };
        let homeless = self.mail.iter().filter(is_homeless);
        let homeless: Vec<u64> = homeless.map(|mail| mail.number).collect();
        if !homeless.is_empty() {
            self.hand_back(|mail| homeless.contains(&mail.number));
        }
    }

    pub(crate) fn hand_back_board(&mut self, board: &Id) {
        self.hand_back(|mail| mail.board == *board);
    }

    pub(crate) fn hand_back_card(&mut self, card: &Id) {
        self.hand_back(|mail| mail.on(card));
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
