//! One open card: what the server said, the changes that it hasn't answered,
//! its comments and what happened to it.
//!
//! Send one change of a card at a time. The next one then goes over the
//! revision that the last one made.
use crate::edit::{Change, Next, applied};
use aulora_api::{
    Id,
    access::Cursor,
    board::{Activity, Card, CardSnapshot, Comment, CommentChange, CommentPage, UpdateCard},
};
use std::collections::{BTreeMap, BTreeSet};

/// The server sends as many with a card.
const ACTIVITY: usize = 50;

#[derive(Clone, Debug)]
pub struct Detail {
    card: Card,
    /// Newest first.
    comments: Vec<Comment>,
    /// Where older comments go on.
    next: Option<Cursor>,
    /// What was heard about comments that aren't here yet.
    heard: BTreeMap<Id, Option<Comment>>,
    /// Comments that were deleted since the card is open.
    lost: BTreeSet<Id>,
    activity: Vec<Activity>,
    waiting: Vec<(u32, Change)>,
    last: u32,
}

impl Detail {
    pub fn new(snapshot: CardSnapshot) -> Self {
        Self {
            card: snapshot.card,
            comments: snapshot.comments.comments,
            next: snapshot.comments.next,
            heard: BTreeMap::new(),
            lost: BTreeSet::new(),
            activity: snapshot.activity,
            waiting: vec![],
            last: 0,
        }
    }

    /// A new snapshot, as after a reconnect. What waits for an answer stays.
    pub fn replace(&mut self, snapshot: CardSnapshot) {
        let (waiting, last) = (std::mem::take(&mut self.waiting), self.last);
        let lost = std::mem::take(&mut self.lost);
        *self = Self {
            waiting,
            lost,
            last,
            ..Self::new(snapshot)
        };
    }

    /// The card as the server has it.
    pub fn held(&self) -> &Card {
        &self.card
    }

    /// The card to show, with what is on its way.
    pub fn card(&self) -> Card {
        let mut card = self.card.clone();
        for (_, change) in &self.waiting {
            if let Next::Send(command) = change.over(&card, &card) {
                card = applied(&card, &command);
            }
        }
        card
    }

    /// Shows a change before the server has it. The number is for
    /// [`Detail::settled`].
    pub fn expect(&mut self, change: Change) -> u32 {
        self.last += 1;
        self.waiting.push((self.last, change));
        self.last
    }

    /// The server carried out this command and made this revision. Its event
    /// can come later.
    pub fn saved(&mut self, command: &UpdateCard, revision: i64) {
        if self.card.summary.revision == command.revision {
            self.card = applied(&self.card, command);
            self.card.summary.revision = revision;
        }
    }

    /// The change is over, whether it worked or not.
    pub fn settled(&mut self, number: u32) {
        self.waiting.retain(|(own, _)| *own != number);
    }

    /// The event `card`, or the answer when someone asked for the card.
    pub fn received(&mut self, card: Card) {
        if card.summary.revision >= self.card.summary.revision {
            self.card = card;
        }
    }

    /// Newest first.
    pub fn comments(&self) -> &[Comment] {
        &self.comments
    }

    /// Ask for the comments before this, if there are any.
    pub fn older(&self) -> Option<&Cursor> {
        self.next.as_ref()
    }

    /// The answer to that question.
    pub fn add_older(&mut self, page: CommentPage) {
        for comment in page.comments {
            if self.comments.iter().any(|own| own.id == comment.id) {
                continue;
            }
            // It can have changed while the answer was on its way.
            match self.heard.remove(&comment.id) {
                Some(None) => {}
                Some(Some(newer)) => self.comments.push(newer),
                None => self.comments.push(comment),
            }
        }
        self.next = page.next;
    }

    /// The server has this text of a comment and made this revision. Its event can come
    /// later, or was here already.
    pub fn comment_saved(&mut self, comment: &Id, body: &str, revision: i64) {
        let mut all = self.comments.iter_mut();
        if let Some(own) = all.find(|own| own.id == *comment)
            && own.revision < revision
        {
            own.body = Some(body.to_owned());
            own.revision = revision;
        }
    }

    /// Whether this comment is deleted, and not only an older one that isn't here yet.
    pub fn has_lost(&self, comment: &Id) -> bool {
        self.lost.contains(comment)
    }

    pub fn comment_changed(&mut self, change: CommentChange) {
        if change.comment.is_none() {
            self.lost.insert(change.id.clone());
        }
        let at = self.comments.iter().position(|own| own.id == change.id);
        let place = |comment: &Comment| (comment.at, comment.id.clone());
        match (at, change.comment) {
            (Some(at), Some(comment)) => self.comments[at] = comment,
            (Some(at), None) => {
                self.comments.remove(at);
            }
            (None, Some(comment))
                if self.next.is_none()
                    || self
                        .comments
                        .last()
                        .is_none_or(|last| place(last) < place(&comment)) =>
            {
                let at = self
                    .comments
                    .partition_point(|own| place(own) > place(&comment));
                self.comments.insert(at, comment);
            }
            (None, comment) => {
                self.heard.insert(change.id, comment);
            }
        }
    }

    /// Newest first.
    pub fn activity(&self) -> &[Activity] {
        &self.activity
    }

    pub fn happened(&mut self, activity: Activity) {
        if self.activity.iter().all(|own| own.id != activity.id) {
            self.activity.insert(0, activity);
            self.activity.truncate(ACTIVITY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        edit::{ItemChange, tests::card},
        live::tests::id,
    };

    fn comment(name: &str, at: i64) -> Comment {
        Comment {
            id: id(name),
            author: id("mira"),
            body: Some(name.into()),
            at,
            updated_at: at,
            revision: 0,
        }
    }

    fn snapshot(comments: Vec<Comment>, next: Option<Cursor>) -> CardSnapshot {
        CardSnapshot {
            card: card(),
            comments: CommentPage { comments, next },
            activity: vec![],
        }
    }

    #[test]
    fn an_answer_and_the_event_of_a_comment_come_in_any_order() {
        let mut detail = Detail::new(snapshot(vec![comment("k1", 5)], None));
        detail.comment_saved(&id("k1"), "mine", 1);
        let own = &detail.comments()[0];
        assert_eq!((own.body.as_deref(), own.revision), (Some("mine"), 1));
        let mut newer = comment("k1", 5);
        newer.revision = 3;
        detail.comment_changed(CommentChange {
            id: id("k1"),
            comment: Some(newer.clone()),
        });
        detail.comment_saved(&id("k1"), "mine again", 2);
        assert_eq!(detail.comments(), [newer]);
    }

    fn tick(id: &str) -> Change {
        let (id, done) = (id.to_owned(), true);
        Change::Item(ItemChange::Tick { id, done })
    }

    fn done(detail: &Detail) -> usize {
        detail.card().summary.checklist_done
    }

    #[test]
    fn two_ticks_show_at_once_and_go_one_after_the_other() {
        let mut detail = Detail::new(snapshot(vec![], None));
        let (one, two) = (detail.expect(tick("1")), detail.expect(tick("2")));
        assert_eq!(
            (done(&detail), detail.held().summary.checklist_done),
            (2, 0)
        );
        let held = detail.held().clone();
        let Next::Send(first) = tick("1").over(&held, &held) else {
            panic!("nothing to send");
        };
        detail.saved(&first, 2);
        detail.settled(one);
        assert_eq!(done(&detail), 2, "nothing jumps before the event");
        let held = detail.held().clone();
        let Next::Send(second) = tick("2").over(&held, &held) else {
            panic!("nothing to send");
        };
        assert_eq!(second.revision, 2);
        assert_eq!(
            second.checklist.unwrap().iter().filter(|i| i.done).count(),
            2
        );
        // It is refused.
        detail.settled(two);
        assert_eq!(done(&detail), 1);
    }

    #[test]
    fn an_answer_changes_nothing_that_is_newer() {
        let mut detail = Detail::new(snapshot(vec![], None));
        let mut newer = card();
        newer.summary.revision = 5;
        newer.summary.title = "Newer".into();
        detail.received(newer.clone());
        let mut late = UpdateCard::new(id("a"), 1);
        late.title = Some("Late".into());
        detail.saved(&late, 2);
        detail.received(card());
        assert_eq!(*detail.held(), newer);
        // A move or the timer leaves the revision as it is.
        newer.summary.column = "done".into();
        detail.received(newer.clone());
        assert_eq!(*detail.held(), newer);
    }

    #[test]
    fn comments_stay_in_order_and_none_comes_back() {
        let next = Some(Cursor {
            at: 20,
            id: "c2".into(),
        });
        let mut detail = Detail::new(snapshot(vec![comment("c3", 30), comment("c2", 20)], next));
        let names = |detail: &Detail| -> Vec<String> {
            let all = detail.comments().iter();
            all.map(|own| own.body.clone().unwrap()).collect()
        };
        let mut change = |name: &str, comment| {
            let id = id(name);
            detail.comment_changed(CommentChange { id, comment });
        };
        change("c4", Some(comment("c4", 40)));
        change("c3", None);
        // Neither of these is here yet.
        change("c0", None);
        let mut edited = comment("c1", 10);
        edited.body = Some("c1 again".into());
        change("c1", Some(edited));
        assert_eq!(names(&detail), ["c4", "c2"]);
        let lost = |name: &str| detail.has_lost(&id(name));
        assert!(lost("c3") && lost("c0") && !lost("c1"), "that one is older");
        detail.add_older(CommentPage {
            comments: vec![comment("c2", 20), comment("c1", 10), comment("c0", 5)],
            next: None,
        });
        assert_eq!(names(&detail), ["c4", "c2", "c1 again"]);
        assert!(detail.older().is_none());
    }

    #[test]
    fn a_reconnect_keeps_what_waits() {
        let mut detail = Detail::new(snapshot(vec![], None));
        detail.expect(tick("1"));
        detail.happened(Activity {
            id: id("x"),
            actor: id("mira"),
            body: None,
            at: 1,
        });
        assert_eq!(detail.activity().len(), 1);
        detail.replace(snapshot(vec![comment("c1", 1)], None));
        assert_eq!((done(&detail), detail.comments().len()), (1, 1));
        assert!(detail.activity().is_empty());
        assert_eq!(detail.expect(tick("2")), 2);
    }
}
