//! Bugs planted on purpose. Only a build with the `planted` feature can switch
//! one on; the simulation must then fail.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Planted {
    /// Accept U because the head holds the queued bytes, with no session proof.
    AcceptByContent,
    /// Send again after a lost final reply without asking what arrived.
    ResendAfterLost,
    /// Save the Changes cursor before the jobs it stands for.
    CursorBeforeJobs,
    /// Trust the first head read of a pull: no second one to check the bytes.
    TrustFirstRead,
    /// The rule R12 first had: whatever is in the ledger when the final chunk
    /// leaves is older than the push's base. Nothing else is looked for but at
    /// the commit and when the watch retires.
    OlderBySeq,
    /// Read a conflicted copy that has not been made.
    ReadUnmadeCopy,
    /// Make the conflicted copy with another grant than the link's.
    BorrowedGrant,
    /// Go on with an upload to a copy although somebody has lost the original.
    SendBeforeAccess,
    /// Leave what Drive displaced owed by name while the sides differ, as long as
    /// Aulora has not written to the file.
    OwedWhileDiverged,
    /// Commit whatever the capture of a revision was served.
    UnverifiedCapture,
    /// Let a capture follow the one with the next earlier time.
    ChainByTime,
    /// Pin what is to be captured without asking whether it is the head.
    PinWithoutLooking,
    /// Ask for a pin again after a lost answer without reading the flag first.
    AskAgainUnread,
    /// Take a gap for the end of the doubt: go over a revision that may be newer
    /// than the pair once its capture has failed. It is marked as gone, which holds
    /// until it is seen again: only what Drive then leaves out is gone over.
    GapEndsDoubt,
    /// Go on with an upload after an interruption whatever the fresh check says.
    ResumeUnchecked,
    /// Go on taking a revision for gone after Drive has shown it once more.
    StillGone,
    /// [`Self::OlderBySeq`], with nothing that makes the ledger safe with two workers: no
    /// lock before an insert, and no second look before the final send.
    UnorderedLedger,
}
