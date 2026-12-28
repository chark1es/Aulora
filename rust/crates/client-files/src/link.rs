//! How a file's link to Google Drive stands, and what somebody can do about it.
use aulora_api::files::{DriveLink, Gap, LinkState, LinkStep};

/// Why a link waits, as the server writes it. There are more, and those need no button of
/// their own.
const AUDIENCE: &str = "the file's audience changed: review it";
const PICK_AGAIN: &str = "pick this file again in Drive to go on";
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
    /// It waits for somebody.
    Waiting,
    Stopped,
}

pub fn standing(link: &DriveLink) -> Standing {
    match link.state {
        LinkState::Stopped => Standing::Stopped,
        LinkState::Blocked => Standing::Waiting,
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
    if !can_edit || link.state == LinkState::Stopped {
        return Vec::new();
    }
    let because = |why: &str| link.reasons.iter().any(|reason| reason == why);
    if because(PICK_AGAIN) {
        return vec![Offer::Pick];
    }
    let mut all = Vec::new();
    if because(AUDIENCE)
        && let Some(audience) = link.audience.clone()
    {
        all.push(Offer::Step(LinkStep::Approve { audience }));
    }
    let others = link.reasons.iter().any(|reason| reason != AUDIENCE);
    if link.state == LinkState::Blocked && others {
        all.push(Offer::Step(LinkStep::Resume));
    }
    all.push(Offer::Step(LinkStep::Retry));
    all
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

    fn link(state: LinkState, reasons: &[&str]) -> DriveLink {
        DriveLink {
            state,
            reasons: reasons.iter().map(|it| (*it).into()).collect(),
            notices: Vec::new(),
            audience: Some("a1".into()),
            revision: 1,
            gaps: Vec::new(),
            pinned: 0,
            headroom: 0,
            early_purge: false,
            copy: None,
        }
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
        let audience = link(LinkState::Blocked, &[AUDIENCE]);
        assert_eq!(of(&audience), ["approve a1", "retry"]);
        let moved = link(LinkState::Blocked, &["the Drive file moved"]);
        assert_eq!(of(&moved), ["resume", "retry"]);
        // Nothing else helps before that.
        let away = link(LinkState::Blocked, &[AUDIENCE, PICK_AGAIN]);
        assert_eq!(of(&away), ["pick"]);
        assert!(offers(&away, false).is_empty());
        assert!(of(&link(LinkState::Stopped, &["the grant was disconnected"])).is_empty());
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
