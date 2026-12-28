//! What an invite is good for, before someone uses it.
use super::WorkspaceView;
use aulora_api::access::{InspectInvite, InvitePreview, InviteStatus, normalize_code};
use aulora_feature::HostAccount as _;
use gpui::{Context, Task};
use jiff::{Timestamp, tz::TimeZone};
use std::time::Duration;

/// How long nobody types before the server is asked. It answers only so many of these.
const REST: Duration = Duration::from_millis(500);
/// A code has at least so many characters.
const SHORTEST: usize = 6;

#[derive(Default)]
pub(super) struct Preview {
    /// The invite in its one form, as in the field.
    code: String,
    /// Whether it is bad, and what to say about it.
    pub words: Option<(bool, String)>,
    looks: Option<Task<()>>,
}

impl WorkspaceView {
    /// Someone typed in the field for the invite, or moved the caret.
    pub(super) fn look_at_invite(&mut self, cx: &mut Context<Self>) {
        let code = normalize_code(&self.invite.value(cx));
        if code == self.preview.code {
            return;
        }
        self.preview = Preview {
            code: code.clone(),
            ..Preview::default()
        };
        cx.notify();
        if code.len() < SHORTEST {
            return;
        }
        self.preview.looks = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let asked = this.update(cx, |this, cx| {
                let access = this.host.account(cx)?;
                Some(access.ask(&InspectInvite { code }, cx))
            });
            let Some(asked) = asked.ok().flatten() else {
                return;
            };
            // If it can't be asked, joining says so.
            let Ok(found) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.preview.words = Some(words(&found, &TimeZone::system()));
                cx.notify();
            });
        }));
    }
}

/// Whether nobody can join with it, and what to say.
fn words(found: &InvitePreview, zone: &TimeZone) -> (bool, String) {
    let bad = match found.status {
        None => Some("There is no such invite. Look at the link or the code again."),
        Some(InviteStatus::Revoked) => Some("This invite was taken back. Ask for another one."),
        Some(InviteStatus::Expired) => Some("This invite has expired. Ask for another one."),
        Some(InviteStatus::Exhausted) => Some("This invite is used up. Ask for another one."),
        Some(InviteStatus::Active) => None,
    };
    if let Some(bad) = bad {
        return (true, bad.to_owned());
    }
    let mut words = format!("This invite is for {}.", found.workspace);
    if let Some(at) = found.expires_at {
        let at = Timestamp::from_millisecond(at).unwrap_or_default();
        let at = at.to_zoned(zone.clone());
        words += &at.strftime(" It works until %-d %B %Y, %H:%M.").to_string();
    }
    if let Some(address) = &found.restricted_to {
        words += &format!(" Only someone with the address {address} can use it.");
    }
    (false, words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_says_what_it_is_good_for() {
        let invite = |status| InvitePreview {
            workspace: "Ridgeline".into(),
            status,
            expires_at: None,
            restricted_to: None,
        };
        let say = |found: &InvitePreview| words(found, &TimeZone::UTC);
        let good = invite(Some(InviteStatus::Active));
        assert_eq!(say(&good), (false, "This invite is for Ridgeline.".into()));
        let bound = InvitePreview {
            expires_at: Some(1_800_000_000_000),
            restricted_to: Some("j***@example.com".into()),
            ..good
        };
        let all = "This invite is for Ridgeline. It works until 15 January 2027, 08:00. Only \
            someone with the address j***@example.com can use it.";
        assert_eq!(say(&bound), (false, all.into()));
        for status in [
            None,
            Some(InviteStatus::Revoked),
            Some(InviteStatus::Expired),
            Some(InviteStatus::Exhausted),
        ] {
            let (bad, words) = say(&invite(status));
            assert!(bad && !words.contains("Ridgeline"), "{words}");
        }
    }
}
