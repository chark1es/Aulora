//! What someone may do on a board. It decides what a client offers. The server
//! checks every request again, by the same rules.
use aulora_api::{
    access::{Me, Permission},
    board::{Board, CardSummary, Comment},
};

/// Why something isn't possible now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// They can look, and not take part, until this time.
    Timeout(i64),
    /// Their roles don't allow it.
    NotAllowed,
    /// The board or the card is archived. It can be restored.
    Archived,
    /// What is stored can't be opened, so nothing may be written over it.
    Damaged,
}

type Allowed = Result<(), Refusal>;

/// One person on one board at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Rights<'a> {
    pub me: &'a Me,
    pub board: &'a Board,
    /// The server's time.
    pub now: i64,
}

/// Whether they may make boards.
pub fn create(me: &Me, now: i64) -> Allowed {
    need(me, Permission::ManageKanban, now)
}

fn need(me: &Me, permission: Permission, now: i64) -> Allowed {
    if let Some(until) = me.timeout_until.filter(|until| *until > now) {
        return Err(Refusal::Timeout(until));
    }
    let has = |permission| me.permissions.has(permission);
    if has(Permission::ViewKanban) && has(permission) {
        Ok(())
    } else {
        Err(Refusal::NotAllowed)
    }
}

impl Rights<'_> {
    fn need(&self, permission: Permission) -> Allowed {
        need(self.me, permission, self.now)
    }

    fn active(&self, card_archived: bool) -> Allowed {
        if self.board.archived || card_archived {
            Err(Refusal::Archived)
        } else {
            Ok(())
        }
    }

    fn whole(&self, card_damaged: bool) -> Allowed {
        if self.board.damaged || card_damaged {
            Err(Refusal::Damaged)
        } else {
            Ok(())
        }
    }

    /// Archive the board, restore and delete it, and delete cards. Also while
    /// it is archived.
    pub fn manage(&self) -> Allowed {
        self.need(Permission::ManageKanban)
    }

    /// Who can see it.
    pub fn share(&self) -> Allowed {
        self.manage()?;
        self.active(false)
    }

    /// Its name, columns and labels.
    pub fn change_board(&self) -> Allowed {
        self.share()?;
        self.whole(false)
    }

    /// Make cards and move them, archive them and bring them back.
    pub fn arrange(&self) -> Allowed {
        self.need(Permission::EditKanban)?;
        self.active(false)?;
        self.whole(false)
    }

    /// Change what is on a card.
    pub fn edit(&self, card: &CardSummary) -> Allowed {
        self.arrange()?;
        self.active(card.archived)?;
        self.whole(card.damaged)
    }

    pub fn attach(&self, card: &CardSummary) -> Allowed {
        self.edit(card)?;
        self.need(Permission::AttachFiles)
    }

    /// Start the timer of a card. Everyone has one for all boards.
    pub fn start_timer(&self, card: &CardSummary) -> Allowed {
        self.need(Permission::EditKanban)?;
        self.active(card.archived)
    }

    /// Stop one's own timer, or for a manager anyone's. Nothing if none runs.
    pub fn stop_timer(&self, card: &CardSummary) -> Allowed {
        let running = card.timer.running.as_ref();
        let own = running.is_some_and(|running| running.user == self.me.user);
        self.need(if own {
            Permission::EditKanban
        } else {
            Permission::ManageKanban
        })
    }

    pub fn comment(&self, card: &CardSummary) -> Allowed {
        self.need(Permission::CommentKanban)?;
        self.active(card.archived)
    }

    /// Change or delete a comment: one's own, or for a manager anyone's.
    pub fn change_comment(&self, comment: &Comment, card: &CardSummary) -> Allowed {
        let own = comment.author == self.me.user && self.need(Permission::CommentKanban).is_ok();
        if !own {
            self.manage()?;
        }
        self.active(card.archived)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{board, id, summary};
    use aulora_api::{access::Permissions, board::Running};

    const ARCHIVED: Allowed = Err(Refusal::Archived);
    const DAMAGED: Allowed = Err(Refusal::Damaged);
    const NO: Allowed = Err(Refusal::NotAllowed);

    fn person(permissions: &[Permission]) -> Me {
        Me {
            user: id("mira"),
            owner: false,
            nickname: None,
            roles: vec![],
            timeout_until: None,
            permissions: Permissions::of(permissions),
            sections: vec![],
        }
    }

    fn rights<'a>(me: &'a Me, board: &'a Board) -> Rights<'a> {
        Rights {
            me,
            board,
            now: 100,
        }
    }

    #[test]
    fn each_right_opens_what_it_does_on_the_server() {
        use Permission::{AttachFiles, CommentKanban, EditKanban, ManageKanban, ViewKanban};
        let (board, card) = (board(), summary("a", "todo"));
        let editor = person(&[ViewKanban, EditKanban]);
        let own = rights(&editor, &board);
        assert_eq!((own.arrange(), own.edit(&card)), (Ok(()), Ok(())));
        assert_eq!((own.attach(&card), own.comment(&card)), (NO, NO));
        assert_eq!(
            (own.manage(), own.share(), create(&editor, 100)),
            (NO, NO, NO)
        );
        let helper = person(&[ViewKanban, EditKanban, AttachFiles, CommentKanban]);
        let own = rights(&helper, &board);
        assert_eq!((own.attach(&card), own.comment(&card)), (Ok(()), Ok(())));
        // Managing boards isn't editing cards.
        let manager = person(&[ViewKanban, ManageKanban]);
        let own = rights(&manager, &board);
        assert_eq!(
            (own.change_board(), create(&manager, 100)),
            (Ok(()), Ok(()))
        );
        assert_eq!((own.arrange(), own.comment(&card)), (NO, NO));
        // Nothing counts without seeing boards.
        let blind = person(&[EditKanban, ManageKanban]);
        assert_eq!(
            (rights(&blind, &board).arrange(), create(&blind, 100)),
            (NO, NO)
        );
    }

    #[test]
    fn what_is_archived_or_damaged_stays_as_it_is() {
        let me = person(&[
            Permission::ViewKanban,
            Permission::EditKanban,
            Permission::CommentKanban,
            Permission::ManageKanban,
        ]);
        let card = summary("a", "todo");
        let mut old = board();
        old.archived = true;
        let own = rights(&me, &old);
        assert_eq!((own.edit(&card), own.comment(&card)), (ARCHIVED, ARCHIVED));
        assert_eq!((own.share(), own.manage()), (ARCHIVED, Ok(())));
        let mut broken = board();
        broken.damaged = true;
        let own = rights(&me, &broken);
        assert_eq!((own.arrange(), own.change_board()), (DAMAGED, DAMAGED));
        assert_eq!((own.share(), own.comment(&card)), (Ok(()), Ok(())));
        let whole = board();
        let own = rights(&me, &whole);
        let mut gone = card.clone();
        gone.archived = true;
        assert_eq!(
            (own.edit(&gone), own.start_timer(&gone)),
            (ARCHIVED, ARCHIVED)
        );
        assert_eq!(own.arrange(), Ok(()), "it can be brought back");
        let mut unreadable = card;
        unreadable.damaged = true;
        assert_eq!(own.edit(&unreadable), DAMAGED);
        assert_eq!(own.start_timer(&unreadable), Ok(()));
    }

    #[test]
    fn a_timeout_leaves_only_looking() {
        let mut me = person(&[Permission::ViewKanban, Permission::EditKanban]);
        me.timeout_until = Some(200);
        let board = board();
        let mut own = rights(&me, &board);
        assert_eq!(own.arrange(), Err(Refusal::Timeout(200)));
        own.now = 200;
        assert_eq!(own.arrange(), Ok(()));
    }

    #[test]
    fn ones_own_timer_and_comments_need_no_manager() {
        use Permission::{CommentKanban, EditKanban, ManageKanban, ViewKanban};
        let board = board();
        let running = |user: &str| {
            let mut card = summary("a", "todo");
            let user = id(user);
            card.timer.running = Some(Running { user, since: 1 });
            card
        };
        let comment = |author: &str| Comment {
            id: id("c"),
            author: id(author),
            body: None,
            at: 1,
            updated_at: 1,
            revision: 0,
        };
        let card = summary("a", "todo");
        let member = person(&[ViewKanban, EditKanban, CommentKanban]);
        let own = rights(&member, &board);
        assert_eq!(own.stop_timer(&running("mira")), Ok(()));
        assert_eq!(own.stop_timer(&running("theo")), NO);
        assert_eq!(own.change_comment(&comment("mira"), &card), Ok(()));
        assert_eq!(own.change_comment(&comment("theo"), &card), NO);
        let manager = person(&[ViewKanban, ManageKanban]);
        let own = rights(&manager, &board);
        assert_eq!(own.stop_timer(&running("theo")), Ok(()));
        // They can't write new ones, and still change those that are there.
        assert_eq!(own.change_comment(&comment("mira"), &card), Ok(()));
        assert_eq!(own.change_comment(&comment("theo"), &card), Ok(()));
    }
}
