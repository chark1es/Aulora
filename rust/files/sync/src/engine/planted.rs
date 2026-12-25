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
    /// The same, with nothing that makes the ledger safe with two workers: no
    /// lock before an insert, and no second look before the final send.
    UnorderedLedger,
}
