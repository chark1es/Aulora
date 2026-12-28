//! Certificates that weren't trusted.

/// Why the system won't trust a server's certificate. Nothing was sent to that server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Expired,
    NotYetValid,
    UnknownAuthority,
    WrongName,
    Revoked,
    /// A rule of the system that has nothing to do with who issued it. Apple refuses what is
    /// valid for more than 825 days, also from an authority that the person installed.
    NotAllowed,
    Unreadable,
}

impl Refusal {
    /// Words that fit any device. An app that knows where its system keeps certificates can
    /// say more.
    pub fn message(self) -> &'static str {
        match self {
            Self::Expired => {
                "The server’s certificate has expired, so nothing was sent. Its operator has to \
                 renew it."
            }
            Self::NotYetValid => {
                "The server’s certificate isn’t valid yet, so nothing was sent. Check the date \
                 and time on this device."
            }
            Self::UnknownAuthority => {
                "This device doesn’t know who issued the server’s certificate, so nothing was \
                 sent. If your organization has its own certificate authority, install its \
                 certificate on this device, then try again."
            }
            Self::WrongName => {
                "The server’s certificate is for another address, so nothing was sent. Check the \
                 address."
            }
            Self::Revoked => {
                "The server’s certificate was withdrawn, so nothing was sent. Ask its operator."
            }
            Self::NotAllowed => {
                "This device’s rules don’t allow the server’s certificate, so nothing was sent. \
                 Most often it is valid for more than 825 days. Its operator has to issue a new \
                 one."
            }
            Self::Unreadable => {
                "The server’s certificate can’t be read, so nothing was sent. Ask its operator."
            }
        }
    }
}
