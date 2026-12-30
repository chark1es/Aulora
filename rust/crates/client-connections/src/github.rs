//! What GitHub has for the reader, in the order and the words in which it is shown.

use aulora_api::github::{
    Comment, File, Filter, Installation, Item, ItemState, Kind, Page, Pull, Reason, Repository,
    Review, ReviewComment, Waiting,
};

use crate::{day::read_moment, words::count};

/// GitHub's own limit for a comment, in characters.
pub const MAX_COMMENT: usize = 65_536;

/// GitHub has no key against doubles, so whoever wrote the comment decides.
pub const UNSURE: &str = "GitHub didn’t answer, so your comment may be there already. Look there \
    before you send it again.";

/// Everybody at GitHub sees who has written a comment. So these stand in the question before one goes
/// out with the account that is connected now, if it was begun with another one.
pub const OTHER_AUTHOR: &str = "You wrote this with another GitHub account.";
/// The same if this device can't say with which one.
pub const UNKNOWN_AUTHOR: &str = "Aulora doesn’t know with which GitHub account you began this.";

/// What has an identity in a list.
pub trait Named {
    type Name: PartialEq;
    fn name(&self) -> Self::Name;
}

macro_rules! named {
    ($($type:ty: $name:ty = |$one:ident| $value:expr;)*) => {$(
        impl Named for $type {
            type Name = $name;
            fn name(&self) -> $name {
                let $one = self;
                $value
            }
        }
    )*};
}

named! {
    Installation: u64 = |one| one.id;
    Repository: String = |one| one.name.to_lowercase();
    Item: (String, u64) = |one| (one.repository.to_lowercase(), one.number);
    Comment: u64 = |one| one.id;
    Review: u64 = |one| one.id;
    ReviewComment: u64 = |one| one.id;
    File: String = |one| one.path.clone();
}

/// A list that is read page by page.
#[derive(Clone, Debug, PartialEq)]
pub struct Pages<T> {
    items: Vec<T>,
    /// The page to ask for next. Nothing at the end.
    next: Option<u32>,
    /// The last one that is here. Nothing before the first.
    last: u32,
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self {
            items: vec![],
            next: Some(1),
            last: 0,
        }
    }
}

impl<T: Named> Pages<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn next(&self) -> Option<u32> {
        self.next
    }

    /// Whether an empty list means that there is nothing. A page can be empty with more after
    /// it, because GitHub counts pull requests as issues.
    pub fn is_empty(&self) -> bool {
        self.is_begun() && self.items.is_empty() && self.next.is_none()
    }

    pub fn is_begun(&self) -> bool {
        self.last > 0
    }

    /// The page on which something new at the end shows up. Before the end is reached, new
    /// things come with the pages that are still to be read.
    pub fn end(&self) -> Option<u32> {
        (self.is_begun() && self.next.is_none()).then_some(self.last)
    }

    /// The answer for this page. The first one replaces everything. One that nobody waits for
    /// changes nothing, such as the second answer to a request that was sent twice.
    pub fn take(&mut self, number: u32, page: Page<T>) -> bool {
        if number == 1 {
            self.items.clear();
        } else if self.next != Some(number) && self.end() != Some(number) {
            return false;
        }
        // Something can move to a later page while someone reads.
        for item in page.items {
            let name = item.name();
            match self.items.iter_mut().find(|there| there.name() == name) {
                Some(there) => *there = item,
                None => self.items.push(item),
            }
        }
        self.next = page.more.then_some(number.saturating_add(1));
        self.last = number;
        true
    }
}

pub const FILTERS: [Filter; 3] = [Filter::Open, Filter::Closed, Filter::All];

pub fn filter(filter: Filter) -> &'static str {
    match filter {
        Filter::Open => "Open",
        Filter::Closed => "Closed",
        Filter::All => "All",
    }
}

pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Issue => "Issue",
        Kind::Pull => "Pull request",
    }
}

/// How an issue or pull request stands, in one word.
pub fn state(state: ItemState, draft: bool) -> &'static str {
    match state {
        ItemState::Open if draft => "Draft",
        ItemState::Open => "Open",
        ItemState::Closed => "Closed",
        ItemState::Merged => "Merged",
    }
}

/// Such as "Pull request #7, open: Faster maps", for a screen reader.
pub fn spoken(item: &Item) -> String {
    let state = state(item.state, item.draft).to_lowercase();
    let (kind, number, title) = (kind(item.kind), item.number, &item.title);
    format!("{kind} #{number}, {state}: {title}")
}

/// The owner and the name of a repository.
pub fn parts(repository: &str) -> Option<(&str, &str)> {
    let (owner, name) = repository.split_once('/')?;
    let good = !owner.is_empty() && !name.is_empty() && !name.contains('/');
    good.then_some((owner, name))
}

/// Finds repositories by any part of their name or description.
pub fn matches(repository: &Repository, words: &str) -> bool {
    let description = repository.description.as_deref().unwrap_or_default();
    let text = format!("{}\n{description}", repository.name).to_lowercase();
    let words = words.to_lowercase();
    words.split_whitespace().all(|word| text.contains(word))
}

/// Whether a pull request can be merged, as far as GitHub knows. Checks of the pull request
/// aren't known here, so never say that everything is fine.
pub fn mergeable(item: &Item, pull: &Pull) -> Option<&'static str> {
    if item.state != ItemState::Open {
        return None;
    }
    Some(match pull.mergeable {
        Some(true) => "No conflicts with the base branch",
        Some(false) => "Conflicts with the base branch",
        None => "GitHub is still looking for conflicts",
    })
}

/// Such as "3 files, 12 lines added, 4 removed".
pub fn size(pull: &Pull) -> String {
    format!(
        "{}, {} added, {} removed",
        count(pull.changed_files, "file", "files"),
        count(pull.additions, "line", "lines"),
        pull.deletions
    )
}

/// What happened to a file.
pub fn change(file: &File) -> &'static str {
    match file.status.as_str() {
        "added" => "Added",
        "removed" => "Deleted",
        "renamed" => "Renamed",
        "copied" => "Copied",
        _ => "Changed",
    }
}

/// Why a file has no lines to show. Nothing if it has some.
pub fn no_lines(file: &File) -> Option<&'static str> {
    match (&file.patch, file.additions + file.deletions) {
        (Some(patch), _) if !patch.is_empty() => None,
        (_, 0) if file.status == "renamed" => Some("Only the name changed."),
        (_, 0) => Some("There are no lines to show, such as for a picture."),
        _ => Some("This change is too large to show here. Open it on GitHub."),
    }
}

/// What a review says, without what people wrote.
pub fn verdict(review: &Review) -> &'static str {
    match review.state.as_str() {
        "APPROVED" => "Approved",
        "CHANGES_REQUESTED" => "Asked for changes",
        "DISMISSED" => "Review withdrawn",
        "PENDING" => "Review not sent yet",
        _ => "Reviewed",
    }
}

/// One entry under an issue or pull request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said<'a> {
    Comment(&'a Comment),
    Review(&'a Review),
}

impl Said<'_> {
    pub fn at(&self) -> Option<i64> {
        match self {
            Self::Comment(comment) => read_moment(&comment.created_at),
            Self::Review(review) => read_moment(review.submitted_at.as_deref()?),
        }
    }

    pub fn author(&self) -> &str {
        let author = match self {
            Self::Comment(comment) => &comment.author,
            Self::Review(review) => &review.author,
        };
        // GitHub shows a deleted account under this name.
        author.as_deref().unwrap_or("ghost")
    }
}

/// Comments and reviews in the order of time. A review that only holds comments on lines has
/// nothing to say here.
pub fn talk<'a>(comments: &'a [Comment], reviews: &'a [Review]) -> Vec<Said<'a>> {
    let says = |review: &&Review| review.state != "COMMENTED" || !review.body.trim().is_empty();
    let reviews = reviews.iter().filter(says).map(Said::Review);
    let mut all: Vec<_> = comments.iter().map(Said::Comment).chain(reviews).collect();
    all.sort_by_key(|said| said.at().unwrap_or(i64::MAX));
    all
}

/// Comments on the same line, the first one and its answers.
pub fn threads(comments: &[ReviewComment]) -> Vec<Vec<&ReviewComment>> {
    let mut threads: Vec<Vec<&ReviewComment>> = vec![];
    for comment in comments {
        let first = comment.reply_to.unwrap_or(comment.id);
        let place = threads.iter_mut().find(|thread| {
            let root = thread[0];
            root.reply_to.unwrap_or(root.id) == first
        });
        match place {
            Some(thread) => thread.push(comment),
            None => threads.push(vec![comment]),
        }
    }
    threads
}

pub fn reason(reason: Reason) -> &'static str {
    match reason {
        Reason::ReviewRequested => "Your review is wanted",
        Reason::ChangesRequested => "Changes were asked for",
        Reason::Assigned => "Assigned to you",
    }
}

/// What waits for the reader, by reason. The same thing shows up once, under the first.
pub fn queue(items: &[Waiting]) -> Vec<(Reason, Vec<&Item>)> {
    let order = [
        Reason::ReviewRequested,
        Reason::ChangesRequested,
        Reason::Assigned,
    ];
    let mut seen = vec![];
    let groups = order.into_iter().map(|reason| {
        let mut group: Vec<&Item> = vec![];
        for waiting in items.iter().filter(|waiting| waiting.reason == reason) {
            let name = waiting.item.name();
            if !seen.contains(&name) {
                seen.push(name);
                group.push(&waiting.item);
            }
        }
        (reason, group)
    });
    groups.filter(|(_, group)| !group.is_empty()).collect()
}

/// Whether a comment can be sent. Nothing if it is empty, which needs no words.
pub fn check(comment: &str) -> Option<Result<&str, &'static str>> {
    let comment = comment.trim();
    if comment.is_empty() {
        return None;
    }
    if comment.chars().count() > MAX_COMMENT {
        return Some(Err(
            "A comment on GitHub can have at most 65,536 characters.",
        ));
    }
    Some(Ok(comment))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(number: u64) -> Item {
        Item {
            repository: "ridgeline/maps".into(),
            number,
            kind: Kind::Pull,
            title: "Faster maps".into(),
            state: ItemState::Open,
            draft: false,
            url: format!("https://github.com/ridgeline/maps/pull/{number}"),
            author: Some("mira".into()),
            labels: vec![],
            updated_at: "2027-06-24T10:00:00Z".into(),
        }
    }

    fn comment(id: u64, at: &str) -> Comment {
        Comment {
            id,
            author: None,
            body: "Fine".into(),
            created_at: at.into(),
            updated_at: at.into(),
            url: String::new(),
        }
    }

    fn review(state: &str, body: &str, at: &str) -> Review {
        Review {
            id: 1,
            author: Some("eli".into()),
            state: state.into(),
            body: body.into(),
            submitted_at: Some(at.into()),
            url: String::new(),
        }
    }

    fn numbers(pages: &Pages<Item>) -> Vec<u64> {
        pages.items().iter().map(|item| item.number).collect()
    }

    #[test]
    fn pages_join_without_showing_anything_twice() {
        let page = |numbers: &[u64], more| Page {
            items: numbers.iter().map(|number| item(*number)).collect(),
            more,
        };
        let mut pages = Pages::default();
        assert!(!pages.is_empty() && pages.next() == Some(1));
        assert!(pages.take(1, page(&[9, 8], true)));
        // Someone opened a new one meanwhile, so 8 has moved to the second page.
        assert!(pages.take(2, page(&[8, 7], true)));
        assert_eq!(numbers(&pages), [9, 8, 7]);
        // The same answer again, and one from before the list was read anew.
        assert!(!pages.take(2, page(&[8, 7], true)));
        assert!(!pages.take(9, page(&[1], false)));
        assert!(pages.take(3, page(&[], false)));
        assert_eq!((numbers(&pages).len(), pages.next()), (3, None));
        // Something was added at the end, so the last page is read again.
        assert_eq!(pages.end(), Some(3));
        assert!(pages.take(3, page(&[6], false)));
        assert_eq!(numbers(&pages), [9, 8, 7, 6]);
        assert!(pages.take(1, page(&[], true)));
        // An empty page isn't the end.
        assert!(!pages.is_empty());
        assert!(pages.take(2, page(&[], false)));
        assert!(pages.is_empty());
    }

    #[test]
    fn the_same_thing_waits_only_once() {
        let waiting = |reason, number| Waiting {
            reason,
            item: item(number),
            entry: None,
        };
        let items = [
            waiting(Reason::Assigned, 1),
            waiting(Reason::Assigned, 2),
            waiting(Reason::ReviewRequested, 1),
        ];
        let groups: Vec<_> = queue(&items)
            .into_iter()
            .map(|(reason, group)| {
                let numbers: Vec<u64> = group.iter().map(|one| one.number).collect();
                (reason, numbers)
            })
            .collect();
        let expected = [
            (Reason::ReviewRequested, vec![1]),
            (Reason::Assigned, vec![2]),
        ];
        assert_eq!(groups, expected);
    }

    #[test]
    fn talk_is_in_the_order_of_time() {
        let comments = [
            comment(1, "2027-06-24T10:00:00Z"),
            comment(2, "2027-06-24T12:00:00Z"),
        ];
        let reviews = [
            review("APPROVED", "", "2027-06-24T11:00:00Z"),
            review("COMMENTED", " ", "2027-06-24T11:30:00Z"),
        ];
        let talk = talk(&comments, &reviews);
        let authors: Vec<_> = talk.iter().map(Said::author).collect();
        assert_eq!(authors, ["ghost", "eli", "ghost"]);
        assert_eq!(verdict(&reviews[0]), "Approved");
    }

    #[test]
    fn answers_stay_with_the_line_they_are_about() {
        let on = |id, reply_to| ReviewComment {
            id,
            reply_to,
            author: None,
            path: "src/main.rs".into(),
            line: Some(4),
            hunk: String::new(),
            body: String::new(),
            created_at: String::new(),
            url: String::new(),
        };
        // The first comment of the last thread is on another page.
        let comments = [
            on(1, None),
            on(2, None),
            on(3, Some(1)),
            on(4, Some(9)),
            on(5, Some(9)),
        ];
        let ids: Vec<Vec<u64>> = threads(&comments)
            .iter()
            .map(|thread| thread.iter().map(|one| one.id).collect())
            .collect();
        assert_eq!(ids, [vec![1, 3], vec![2], vec![4, 5]]);
    }

    #[test]
    fn states_are_told_in_words() {
        let mut one = item(7);
        assert_eq!(spoken(&one), "Pull request #7, open: Faster maps");
        one.draft = true;
        assert_eq!(state(one.state, one.draft), "Draft");
        let pull = Pull {
            base: "main".into(),
            head: "maps".into(),
            additions: 1,
            deletions: 4,
            changed_files: 3,
            mergeable: Some(false),
            reviewers: vec![],
        };
        assert_eq!(size(&pull), "3 files, 1 line added, 4 removed");
        assert!(mergeable(&one, &pull).unwrap().starts_with("Conflicts"));
        one.state = ItemState::Merged;
        assert_eq!(mergeable(&one, &pull), None);
        assert_eq!(state(one.state, one.draft), "Merged");
    }

    #[test]
    fn a_file_without_lines_says_why() {
        let mut file = File {
            path: "a.png".into(),
            previous_path: None,
            status: "modified".into(),
            additions: 0,
            deletions: 0,
            patch: None,
        };
        assert!(no_lines(&file).unwrap().contains("picture"));
        file.additions = 90_000;
        assert!(no_lines(&file).unwrap().contains("too large"));
        file.patch = Some("@@ -1 +1 @@".into());
        assert_eq!(no_lines(&file), None);
    }

    #[test]
    fn names_and_comments_are_checked() {
        assert_eq!(parts("ridgeline/maps"), Some(("ridgeline", "maps")));
        for bad in ["maps", "/maps", "a/", "a/b/c"] {
            assert_eq!(parts(bad), None, "{bad}");
        }
        assert_eq!(check("  "), None);
        assert_eq!(check(" Fine. "), Some(Ok("Fine.")));
        assert!(check(&"a".repeat(MAX_COMMENT + 1)).unwrap().is_err());
    }
}
