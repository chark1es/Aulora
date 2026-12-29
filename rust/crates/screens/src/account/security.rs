//! How someone signs in: the address, the password, the second factor and other providers.
//! Also the question for the password or a code before something important.

use aulora_api::identity::GetMe;
use aulora_api_client::Secret;
use aulora_settings::{How, Page};

use super::{Act, Pane, Seen, form, listed};
use crate::{
    Numbers, signing_out,
    view::{Action, Button, Kind, View},
};

/// In groups of four, as people read and type it.
fn grouped(key: &str) -> String {
    let all: Vec<char> = key.chars().collect();
    let groups = all.chunks(4).map(|group| group.iter().collect::<String>());
    groups.collect::<Vec<_>>().join(" ")
}

fn codes_left(left: usize) -> String {
    match left {
        0 => "No backup code is left.".into(),
        1 => "1 backup code is left.".into(),
        many => format!("{many} backup codes are left."),
    }
}

impl Seen<'_> {
    /// The state of [`Page::Security`] on one of its forms.
    fn on_security(&self, mut view: View) -> View {
        view.busy = self.settings.is_busy(&Page::Security);
        view.status = self.status(&Page::Security, &self.settings.answer(&GetMe {}));
        if view.busy && view.status.is_none() {
            view.status = Some("One moment…".into());
        }
        view
    }

    pub(super) fn security(&self, numbers: &mut Numbers) -> View {
        let mut list = self.list(numbers, "security");
        if let Some(me) = self.me() {
            if me.email_verified {
                list.row("address", "Email address", me.email.clone());
            } else {
                let detail = format!("{}, not confirmed yet", me.email);
                let open = self.open(Pane::Address);
                list.tap("address", "Email address", detail, open, "Confirm");
            }
            let detail = if me.has_password {
                "Change it"
            } else {
                "You have none yet"
            };
            let open = self.open(Pane::Password);
            list.tap("password", "Password", detail, open, "Open");
            let detail = if me.factor {
                format!("On. {}", codes_left(me.backup_codes_left))
            } else {
                "Off. It asks for a code from an app when you sign in on a new device.".into()
            };
            let open = self.open(Pane::Factor);
            list.tap("factor", "Second factor", detail, open, "Open");

            let methods = self.settings.methods().value;
            let offered = methods.map_or(&[][..], |methods| methods.providers.as_slice());
            if !(offered.is_empty() && me.providers.is_empty()) {
                list.heading("Other ways to sign in");
            }
            if self.settings.visit().is_some() {
                let detail = "It leads back here. Tap to stop waiting for it.";
                let stop = self.act(Act::StopWaiting);
                list.tap(
                    "visit",
                    "Go on in your browser",
                    detail,
                    stop,
                    "Stop waiting",
                );
            }
            let offered = offered.iter().map(|one| (&one.id, one.name.as_str(), true));
            // The server may not offer one any more that is still connected.
            let known: Vec<_> = offered.collect();
            let old = me.providers.iter();
            let old = old.filter(|id| known.iter().all(|(own, ..)| own != id));
            let old: Vec<_> = old.map(|id| (id, id.as_str(), false)).collect();
            for (id, name, is_offered) in known.into_iter().chain(old) {
                let key = format!("provider {id}");
                if !me.providers.contains(id) {
                    let connect = self.act(Act::Connect(id.clone()));
                    list.tap(&key, name, "Not connected", connect, "Connect");
                    continue;
                }
                let detail = if is_offered {
                    "Connected"
                } else {
                    "Connected, and this server doesn’t offer it now"
                };
                let question = self.ask(
                    format!("Disconnect {name}?"),
                    "You can’t sign in with it any more, until you connect it again.",
                    "Disconnect",
                    Act::Unlink(id.clone()),
                );
                list.tap(&key, name, detail, question, "Disconnect");
            }
        }
        self.on_security(listed(Page::Security.title(), vec![], list.rows))
    }

    pub(super) fn password(&self) -> View {
        let Some(me) = self.me() else {
            return self.on_security(form("Password", "", vec![], vec![]));
        };
        let mut text = String::from(
            "Every other device has to sign in again then, and keeps what it hasn’t sent. If you \
             lost one, sign it out under Devices instead: that deletes everything on it.",
        );
        if let Some(methods) = self.settings.methods().value {
            let least = methods.min_password_length;
            text = format!("It takes at least {least} characters. {text}");
        }
        let (word, fields) = if me.has_password {
            let fields = vec![Kind::CurrentPassword, Kind::ChangedPassword];
            ("Change password", fields)
        } else {
            ("Set a password", vec![Kind::ChangedPassword])
        };
        let main = Button::main(Action::Continue, word);
        self.on_security(form(word, text, fields, vec![main]))
    }

    pub(super) fn address(&self) -> View {
        let title = "Confirm your address";
        let Some(me) = self.me() else {
            return self.on_security(form(title, "", vec![], vec![]));
        };
        if me.email_verified {
            let text = format!("{} is confirmed.", me.email);
            return self.on_security(form(title, text, vec![], vec![]));
        }
        let send = self.act(Act::MailCode);
        let view = if self.settings.is_verifying() {
            let text = format!("Enter the code that was mailed to {}.", me.email);
            let buttons = vec![
                Button::main(Action::Continue, "Confirm"),
                Button::other(send, "Send another code"),
            ];
            form(title, text, vec![Kind::Code], buttons)
        } else {
            let text = format!(
                "Aulora mails a code to {}, and you enter it here.",
                me.email
            );
            form(title, text, vec![], vec![Button::main(send, "Send a code")])
        };
        self.on_security(view)
    }

    pub(super) fn factor(&self) -> View {
        let title = "Second factor";
        if let Some(shown) = self.settings.revealed(&Page::Security) {
            let codes: Vec<&str> = shown.texts.iter().map(Secret::expose).collect();
            let text = format!("{}\n\n{}", shown.what.message(), codes.join("\n"));
            let buttons = vec![
                Button::main(self.act(Act::CopyCodes), "Copy all"),
                Button::other(self.act(Act::HideCodes), "They’re somewhere safe"),
            ];
            return self.on_security(form("Backup codes", text, vec![], buttons));
        }
        let Some(me) = self.me() else {
            return self.on_security(form(title, "", vec![], vec![]));
        };
        let view = if me.factor {
            let text = format!("It’s on. {}", codes_left(me.backup_codes_left));
            let buttons = vec![
                Button::other(self.act(Act::RenewCodes), "Make new backup codes"),
                Button::danger(self.open(Pane::FactorOff), "Turn it off"),
            ];
            form(title, text, vec![], buttons)
        } else if let Some(enrolling) = self.settings.enrolling() {
            let text = format!(
                "Add this key to your authenticator app, and then enter the code that it shows. \
                 Until then, nothing is different.\n\n{}",
                grouped(enrolling.key.expose())
            );
            let buttons = vec![
                Button::main(Action::Continue, "Turn on"),
                Button::other(
                    self.act(Act::OpenAuthenticator),
                    "Open my authenticator app",
                ),
                Button::other(self.act(Act::CopyKey), "Copy the key"),
            ];
            form(title, text, vec![Kind::Code], buttons)
        } else {
            let text = "When you sign in on a new device, Aulora then also asks for a code from \
                an authenticator app, such as the one for passwords on your phone.";
            let begin = Button::main(self.act(Act::Enroll), "Set it up");
            form(title, text, vec![], vec![begin])
        };
        self.on_security(view)
    }

    pub(super) fn factor_off(&self) -> View {
        let text = "Enter a code from your authenticator app, or a backup code. After that, nobody \
            is asked for a code any more when they sign in as you.";
        let off = Button::danger(Action::Continue, "Turn off");
        let title = "Turn off the second factor";
        self.on_security(form(title, text, vec![Kind::Code], vec![off]))
    }

    /// The server asks for this before some changes. What waits goes on by itself afterwards.
    pub(super) fn prove(&self) -> View {
        let title = "Confirm that it’s you";
        let cancel = Button::other(Action::Back, "Cancel");
        let Some(proof) = self.settings.proof() else {
            return form(title, "", vec![], vec![cancel]);
        };
        let Some(how) = proof.how else {
            let mut view = form(title, "", vec![], vec![cancel]);
            view.status = Some("Loading…".into());
            return view;
        };
        let go_on = Button::main(Action::Continue, "Go on");
        let (fields, first) = match how {
            How::Password => (vec![Kind::Password], go_on),
            How::Code => (vec![Kind::Code], go_on),
            How::SignInAgain => {
                let out = signing_out(self.account, self.loss);
                (vec![], Button::danger(out, "Sign out"))
            }
        };
        let mut view = form(title, how.message(), fields, vec![first, cancel]);
        view.busy = proof.is_busy;
        let waits = proof.is_busy.then(|| "One moment…".to_owned());
        view.status = proof.problem.or(waits);
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_easy_to_type() {
        assert_eq!(grouped("JBSWY3DPEH"), "JBSW Y3DP EH");
        assert_eq!(grouped(""), "");
    }
}
