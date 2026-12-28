//! How a file's link to Google Drive stands, and what somebody can do about it.
use aulora_api::files::{DriveHistory, DriveLink, Ending, Gap, LinkState, LinkStep};

/// Why a link waits, as the server writes it. There are more, and those need no button of
/// their own.
const AUDIENCE: &str = "the file's audience changed: review it";
const MOVED: &str = "the Drive file moved";
const PICK_AGAIN: &str = "pick this file again in Drive to go on";
/// Only connecting that account again brings it back.
const DISCONNECTED: &str = "the grant was disconnected";
/// Nothing brings it back. The file's next answer has this link no more.
const ENDED: &str = "the link was ended";
/// A save of which nobody knows whether Drive has it.
const UNCERTAIN: &str = "G8";

/// In one word, for a list and for the header of a file. It says nothing about whether the
/// file itself is saved: keep the two apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Both sides are the same, or will be in a moment.
    Synced,
    /// It goes on, and a version is missing or in doubt.
    Gaps,
    /// It waits for somebody, or for both sides to be the same again.
    Waiting,
    /// The account isn't connected any more, or somebody has ended the link.
    Stopped,
}

/// The same as a sentence, and whether somebody should look at it.
pub fn stands(link: &DriveLink) -> (&'static str, bool) {
    match (standing(link), link.is_copy) {
        (Standing::Synced, false) => ("Linked to Google Drive. Both are kept the same.", false),
        (Standing::Gaps, false) => (
            "Linked to Google Drive. Some versions are missing or in doubt.",
            true,
        ),
        (Standing::Waiting, false) => (
            "The link to Google Drive has stopped until somebody looks at it.",
            true,
        ),
        (Standing::Synced, true) => (
            "Google Drive also has a copy with your version. It is kept up to date until somebody \
             decides between the two.",
            false,
        ),
        (Standing::Gaps, true) => (
            "Google Drive also has a copy with your version. Some versions of it are missing or in \
             doubt.",
            true,
        ),
        (Standing::Waiting, true) => (
            "Google Drive also has a copy with your version. Nothing goes to it for now.",
            true,
        ),
        (Standing::Stopped, _) => ("The link to Google Drive has ended.", false),
    }
}

fn because(link: &DriveLink, why: &str) -> bool {
    link.reasons.iter().any(|reason| reason == why)
}

fn is_over(link: &DriveLink) -> bool {
    because(link, DISCONNECTED) || because(link, ENDED)
}

pub fn standing(link: &DriveLink) -> Standing {
    match link.state {
        LinkState::Stopped if is_over(link) => Standing::Stopped,
        // Nothing moves until a person has done something, or only pulls go on.
        LinkState::Stopped | LinkState::Blocked => Standing::Waiting,
        LinkState::Active if link.gaps.iter().any(|gap| !gap.reviewed) => Standing::Gaps,
        LinkState::Active => Standing::Synced,
    }
}

/// A button. Only what the server would take now is offered, and only to editors.
#[derive(Clone, Debug)]
pub enum Offer {
    /// Send this.
    Step(LinkStep),
    /// Open Google's picker: only that brings the file back.
    Pick,
    /// Choose the file that has the bytes of the missing version, and send
    /// [`LinkStep::Supply`] with its upload.
    Supply { gap: i64 },
}

/// What can be done about the link as a whole. The first one is what its reasons ask for.
pub fn offers(link: &DriveLink, can_edit: bool) -> Vec<Offer> {
    if !can_edit || is_over(link) {
        return Vec::new();
    }
    if because(link, PICK_AGAIN) {
        return vec![Offer::Pick];
    }
    // Only a stopped link waits for a person. Whatever else is open closes by itself.
    if link.state != LinkState::Stopped {
        return vec![Offer::Step(LinkStep::Retry)];
    }
    let mut all = Vec::new();
    if because(link, AUDIENCE)
        && let Some(audience) = link.audience.clone()
    {
        all.push(Offer::Step(LinkStep::Approve { audience }));
    }
    // A save that nobody is sure of has a button beside its version.
    let of_file = |reason: &String| reason != AUDIENCE && !reason.starts_with(UNCERTAIN);
    if link.reasons.iter().any(of_file) && !(because(link, MOVED) && !is_holder(link)) {
        all.push(Offer::Step(LinkStep::Resume));
    }
    all
}

/// The server gives an audience to nobody else.
fn is_holder(link: &DriveLink) -> bool {
    link.audience.is_some()
}

/// Why the link stands until the person whose Google account it uses has done something, for
/// everybody else. [`DriveLink::holder`] says who that is.
pub fn asks_holder(link: &DriveLink) -> Option<&'static str> {
    if is_holder(link) {
        None
    } else if because(link, AUDIENCE) {
        Some(
            "Other people can use this file now. The person whose Google account it is linked with \
             has to agree to them first.",
        )
    } else if because(link, MOVED) {
        Some(
            "This file was moved in Google Drive, where other people may be able to read it. Only \
             the person whose Google account it is linked with can let the link follow it.",
        )
    } else {
        None
    }
}

/// Other people can use the file now, and only the person whose Google account the link uses can
/// agree to them. The server gives nobody else an audience, so say whom it waits for.
pub fn waits_for_holder(link: &DriveLink) -> bool {
    link.audience.is_none() && because(link, AUDIENCE)
}

/// The question before a link is ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ends {
    /// For [`LinkStep::End`], together with this very text: the server refuses if more is open by
    /// then. Ask for the link again when the question is opened.
    pub seen: Ending,
    /// Each is a paragraph of its own.
    pub text: Vec<&'static str>,
    /// The two buttons.
    pub end: &'static str,
    pub keep: &'static str,
}

impl Ends {
    pub fn step(&self) -> LinkStep {
        LinkStep::End { seen: self.seen }
    }
}

/// On the button that opens the question.
pub const END: &str = "End the link…";
/// Once it is done.
pub const HAS_ENDED: &str =
    "The link to Google Drive has ended. Both files stay as they are, each on its own.";

/// What ending this link does, for those who may. Nothing if this person may not.
pub fn ends(link: &DriveLink) -> Option<Ends> {
    let seen = link.ending?;
    let mut text = vec![
        "Both files stay as they are, here and in Google Drive. Nothing goes back and forth \
         between them any more. The versions that Aulora has stay here, as those of any other \
         file do.",
        "This can’t be undone. If you link the file again later, that makes a new file here.",
    ];
    let open = [
        (
            seen.conflict,
            "Both sides have changed, and nobody has decided between the versions yet. Both are \
             kept here, and you can still decide. What you decide doesn’t go to Google Drive any \
             more.",
        ),
        (
            seen.unsent,
            "The newest version from here isn’t in Google Drive yet. It stays here, and Google \
             Drive keeps the older one.",
        ),
        (
            seen.uncertain,
            "Nobody knows yet whether an upload has reached Google Drive. The version stays here \
             either way. Look in Google Drive afterwards whether it is there too.",
        ),
        (
            seen.missing,
            "Google Drive has a version that isn’t here yet. It stays in Google Drive only.",
        ),
    ];
    let waits = open.iter().any(|(is, _)| *is);
    text.extend(open.iter().filter(|(is, _)| *is).map(|(_, words)| *words));
    if seen.copy {
        text.push(
            "There is a separate copy in Google Drive from when both sides had changed. It stays \
             there, and whoever can see it there still can, until somebody changes that in Google \
             Drive.",
        );
    }
    // Without the account nothing gets done by waiting.
    let waits = waits && !because(link, DISCONNECTED);
    if waits {
        text.push("You can wait until that is done, or end the link all the same.");
    }
    let (end, keep) = match waits {
        true => ("End it all the same", "Wait"),
        false => ("End the link", "Keep the link"),
    };
    Some(Ends {
        seen,
        text,
        end,
        keep,
    })
}

/// For [`DriveLink::waiting_since`], with that time in words.
pub fn turn(when: &str) -> String {
    format!(
        "A version of this file has waited since {when} for its turn. It goes on by itself, and \
         nothing is lost."
    )
}

/// With so many places left or fewer, Aulora keeps only what its own saves replace.
const RESERVED: u32 = 60;

/// What Drive's history of a file holds, in words. Show it before a file is linked and afterwards.
pub fn depth(history: &DriveHistory) -> String {
    let versions = match history.versions {
        1 => "one version".to_owned(),
        many => format!("{many} versions"),
    };
    let pinned = match history.pinned {
        0 => "None of them is".to_owned(),
        1 => "One of them is".to_owned(),
        many => format!("{many} of them are"),
    };
    let only = match history.headroom {
        ..=RESERVED => ", for versions that a save from here replaces",
        _ => "",
    };
    let more = match history.headroom {
        0 => "Aulora keeps no more there, so a version that somebody replaces can be lost."
            .to_owned(),
        1 => format!("Aulora can keep one more there{only}."),
        many => format!("Aulora can keep {many} more there{only}."),
    };
    let purge = if history.early_purge {
        " The next upload can make Google Drive delete old ones earlier than after 30 days."
    } else {
        ""
    };
    format!(
        "Google Drive has at least {versions} of this file. {pinned} kept for good. {more}{purge}"
    )
}

/// What can be done about one version that is missing or in doubt.
pub fn gap_offers(gap: &Gap, can_edit: bool) -> Vec<Offer> {
    if !can_edit || gap.reviewed {
        return Vec::new();
    }
    if gap.reason == UNCERTAIN {
        return vec![Offer::Step(LinkStep::Review { gap: gap.id })];
    }
    vec![
        Offer::Supply { gap: gap.id },
        Offer::Step(LinkStep::Acknowledge { gap: gap.id }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_is_told_in_numbers_and_with_what_can_be_lost() {
        let mut history = DriveHistory {
            versions: 102,
            pinned: 3,
            unpinned: 99,
            headroom: 177,
            early_purge: false,
        };
        assert_eq!(
            depth(&history),
            "Google Drive has at least 102 versions of this file. 3 of them are kept for good. \
             Aulora can keep 177 more there."
        );
        (history.unpinned, history.early_purge) = (100, true);
        assert!(depth(&history).ends_with("earlier than after 30 days."));
        history.headroom = 60;
        let last = "keep 60 more there, for versions that a save from here replaces.";
        assert!(depth(&history).contains(last));
        history.headroom = 0;
        assert!(depth(&history).contains("can be lost"));
        let new = DriveHistory {
            versions: 1,
            headroom: 1,
            ..DriveHistory::default()
        };
        assert!(depth(&new).contains("at least one version of this file. None of them is kept"));
    }

    #[test]
    fn only_whose_account_it_is_can_agree_to_new_people() {
        let mut waiting = link(LinkState::Stopped, &[AUDIENCE]);
        let approves = |link: &DriveLink| {
            let all = offers(link, true);
            all.iter()
                .any(|it| matches!(it, Offer::Step(LinkStep::Approve { .. })))
        };
        assert!(approves(&waiting) && !waits_for_holder(&waiting));
        waiting.audience = None;
        assert!(!approves(&waiting) && waits_for_holder(&waiting));
        let other = link(LinkState::Stopped, &["the Drive file moved"]);
        assert!(!waits_for_holder(&DriveLink {
            audience: None,
            ..other
        }));
    }

    #[test]
    fn only_whose_account_it_is_lets_a_link_follow_a_moved_file() {
        let mut moved = link(LinkState::Stopped, &[MOVED]);
        assert_eq!((offers(&moved, true).len(), asks_holder(&moved)), (1, None));
        moved.audience = None;
        assert!(offers(&moved, true).is_empty());
        assert!(asks_holder(&moved).unwrap().contains("was moved"));
        // Anybody who can edit it goes on with one that was in the trash.
        let mut trashed = link(LinkState::Stopped, &["the Drive file is in the trash"]);
        trashed.audience = None;
        assert_eq!(
            (offers(&trashed, true).len(), asks_holder(&trashed)),
            (1, None)
        );
    }

    fn link(state: LinkState, reasons: &[&str]) -> DriveLink {
        DriveLink {
            state,
            reasons: reasons.iter().map(|it| (*it).into()).collect(),
            notices: Vec::new(),
            waiting_since: None,
            audience: Some("a1".into()),
            holder: None,
            revision: 1,
            gaps: Vec::new(),
            history: DriveHistory::default(),
            copy: None,
            is_copy: false,
            ending: None,
        }
    }

    #[test]
    fn a_copy_isn_t_taken_for_the_link_of_the_file() {
        for (state, reasons) in [
            (LinkState::Active, &[][..]),
            (LinkState::Blocked, &["diverged"][..]),
        ] {
            let mut own = link(state, reasons);
            let of_file = stands(&own);
            own.is_copy = true;
            let of_copy = stands(&own);
            assert!(
                of_copy.0.contains("a copy with your version"),
                "{of_copy:?}"
            );
            assert!(!of_file.0.contains("copy") && of_file.1 == of_copy.1);
        }
    }

    #[test]
    fn whoever_may_end_a_link_reads_first_what_that_does() {
        let mut link = link(LinkState::Active, &[]);
        assert_eq!(ends(&link), None, "the server lets only some do it");
        link.ending = Some(Ending::default());
        let plain = ends(&link).unwrap();
        assert_eq!((plain.end, plain.keep), ("End the link", "Keep the link"));
        assert_eq!(plain.text.len(), 2);
        for words in [
            "stay as they are",
            "back and forth",
            "stay here",
            "any other file",
        ] {
            assert!(plain.text[0].contains(words), "{words}");
        }
        assert!(plain.text[1].contains("can’t be undone"));
        assert!(matches!(plain.step(), LinkStep::End { seen } if seen == Ending::default()));
    }

    #[test]
    fn what_is_still_open_is_named_and_can_be_waited_for() {
        let mut link = link(LinkState::Active, &[]);
        let one = |set: fn(&mut Ending)| {
            let mut one = Ending::default();
            set(&mut one);
            one
        };
        for (open, words) in [
            (one(|it| it.unsent = true), "isn’t in Google Drive yet"),
            (one(|it| it.uncertain = true), "Nobody knows yet"),
            (one(|it| it.missing = true), "isn’t here yet"),
            (one(|it| it.conflict = true), "Both are kept here"),
        ] {
            link.ending = Some(open);
            let asked = ends(&link).unwrap();
            assert!(asked.text[2].contains(words), "{words}: {asked:?}");
            assert_eq!((asked.text.len(), asked.keep), (4, "Wait"));
            assert_eq!(asked.seen, open);
        }
        // The copy is no reason to wait.
        link.ending = Some(one(|it| it.copy = true));
        let asked = ends(&link).unwrap();
        assert!(asked.text[2].contains("whoever can see it there still can"));
        assert_eq!((asked.text.len(), asked.keep), (3, "Keep the link"));
        // Nor does it help to wait for an account that isn't connected any more.
        link.ending = Some(one(|it| it.unsent = true));
        (link.state, link.reasons) = (LinkState::Stopped, vec![DISCONNECTED.into()]);
        let asked = ends(&link).unwrap();
        assert_eq!((asked.text.len(), asked.keep), (3, "Keep the link"));
    }

    #[test]
    fn an_ended_link_offers_nothing() {
        let over = link(LinkState::Stopped, &["diverged", ENDED]);
        assert_eq!(standing(&over), Standing::Stopped);
        assert!(offers(&over, true).is_empty());
    }

    fn gap(reason: &str) -> Gap {
        Gap {
            id: 7,
            reason: reason.into(),
            detail: String::new(),
            reviewed: false,
        }
    }

    #[test]
    fn a_link_asks_for_what_its_reason_needs() {
        let of = |link: &DriveLink| {
            let steps = offers(link, true).into_iter().map(|offer| match offer {
                Offer::Step(LinkStep::Approve { audience }) => format!("approve {audience}"),
                Offer::Step(LinkStep::Resume) => "resume".into(),
                Offer::Step(LinkStep::Retry) => "retry".into(),
                Offer::Pick => "pick".into(),
                other => panic!("{other:?}"),
            });
            steps.collect::<Vec<_>>()
        };
        assert_eq!(of(&link(LinkState::Active, &[])), ["retry"]);
        let audience = link(LinkState::Stopped, &[AUDIENCE]);
        assert_eq!(of(&audience), ["approve a1"]);
        let moved = link(LinkState::Stopped, &["the Drive file moved"]);
        assert_eq!(of(&moved), ["resume"]);
        let both = link(LinkState::Stopped, &[AUDIENCE, "the Drive file moved"]);
        assert_eq!(of(&both), ["approve a1", "resume"]);
        let unsure = link(LinkState::Stopped, &["G8: complete bytes, uncommitted"]);
        assert!(of(&unsure).is_empty());
        let diverged = link(LinkState::Blocked, &["diverged"]);
        assert_eq!(of(&diverged), ["retry"]);
        // Nothing else helps before that.
        let away = link(LinkState::Stopped, &[AUDIENCE, PICK_AGAIN]);
        assert_eq!(of(&away), ["pick"]);
        assert!(offers(&away, false).is_empty());
        let ended = link(LinkState::Stopped, &[DISCONNECTED]);
        assert!(of(&ended).is_empty());
        assert_eq!(standing(&ended), Standing::Stopped);
        assert_eq!(standing(&moved), Standing::Waiting);
    }

    #[test]
    fn a_doubt_is_reviewed_and_a_loss_is_filled_or_accepted() {
        let doubt = gap_offers(&gap("G8"), true);
        assert!(matches!(
            doubt[..],
            [Offer::Step(LinkStep::Review { gap: 7 })]
        ));
        let loss = gap_offers(&gap("G2"), true);
        assert!(matches!(
            loss[..],
            [
                Offer::Supply { gap: 7 },
                Offer::Step(LinkStep::Acknowledge { gap: 7 })
            ]
        ));
        let mut done = gap("G2");
        done.reviewed = true;
        assert!(gap_offers(&done, true).is_empty() && gap_offers(&gap("G2"), false).is_empty());
    }

    #[test]
    fn a_gap_shows_until_somebody_has_looked() {
        let mut link = link(LinkState::Active, &[]);
        assert_eq!(standing(&link), Standing::Synced);
        link.gaps.push(gap("G2"));
        assert_eq!(standing(&link), Standing::Gaps);
        link.gaps[0].reviewed = true;
        assert_eq!(standing(&link), Standing::Synced);
        link.state = LinkState::Blocked;
        assert_eq!(standing(&link), Standing::Waiting);
    }
}
