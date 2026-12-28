//! UnifiedPush: another app on the phone, such as ntfy, takes the pushes that wake this one, in
//! place of Google's services. The server sends them to an address that this app gives out. Only
//! on Android.
//!
//! An app says what there is with [`Client::can_be_woken_by`], does what
//! [`Alert::Register`](crate::alerts::Alert::Register) and
//! [`Alert::Unregister`](crate::alerts::Alert::Unregister) want, and passes on what comes back
//! with [`Client::distributor_said`]. Everybody on the phone can send it something, so it looks at
//! [`registration`] first, also before it starts for a push.

use std::fmt;

use aulora_account::{Do, Now};
use aulora_api::notifications::{PushKeys, PushSettings};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Client,
    asking::{Choice, Pick},
    view::Action,
};

/// The longest address that the protocol has.
const LONGEST: usize = 1000;

/// An app that takes pushes for others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distributor {
    /// What the system calls it.
    pub app: String,
    /// What people call it.
    pub name: String,
}

/// What can wake this phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wakers {
    pub google: bool,
    pub distributors: Vec<Distributor>,
}

/// This phone's place at a distributor. Only the two of them know the token, so whatever comes
/// with it is from there.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub app: String,
    pub token: String,
    /// The VAPID key of the one server that may send here, for an app that wants to know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapid: Option<String>,
}

impl fmt::Debug for Registration {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "Registration at {}", self.app)
    }
}

/// What a distributor says about a registration, each with its token.
pub enum Said {
    /// Pushes for this phone go to this address now. `keys` seal them, so that nobody in between
    /// can read them. The phone keeps its half to itself.
    Address {
        token: String,
        address: String,
        keys: Option<PushKeys>,
    },
    /// It couldn't register this phone, for a reason in the words of the protocol.
    Failed { token: String, why: String },
    /// Nothing comes any more, for example because somebody has removed it there.
    Gone { token: String },
}

impl Said {
    pub(crate) fn token(&self) -> &str {
        match self {
            Self::Address { token, .. } | Self::Failed { token, .. } | Self::Gone { token } => {
                token
            }
        }
    }
}

/// The registration in what [`Alert::Keep`](crate::alerts::Alert::Keep) had last.
pub fn registration(kept: &str) -> Option<Registration> {
    let kept: Value = serde_json::from_str(kept).ok()?;
    serde_json::from_value(kept["unified"]["at"].clone()).ok()
}

/// What is in a push, for [`Client::pushed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Push {
    /// `serverId`.
    pub server: String,
    /// `messageId`.
    pub wake: Option<String>,
    pub kind: Option<String>,
}

pub fn read_push(bytes: &[u8]) -> Option<Push> {
    let push: Value = serde_json::from_slice(bytes).ok()?;
    let text = |name: &str| push[name].as_str().map(str::to_owned);
    Some(Push {
        server: text("serverId")?,
        wake: text("messageId"),
        kind: text("kind"),
    })
}

/// Who wakes this phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum By {
    /// Apple or Google.
    #[default]
    System,
    App(String),
    /// There are several, and somebody has to choose.
    Open,
    Nobody,
}

impl By {
    /// Whether this server can do its part.
    pub fn fits(&self, settings: &PushSettings) -> bool {
        match self {
            Self::System => settings.relay,
            Self::App(_) | Self::Open => settings.unified_push,
            Self::Nobody => false,
        }
    }
}

/// Why nothing comes through the distributor, as far as somebody can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// It waits for somebody, for example to sign in there.
    Waits,
    /// It wants every server to prove itself, and ours can't.
    Unfit,
    /// It takes pushes from one server only, and that is the one of another workspace.
    Single,
    /// The server of this workspace doesn't use UnifiedPush.
    Server,
    /// That server doesn't send to the distributor's address.
    Refused,
}

/// What stays after a restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    /// The app that somebody prefers, also to Google's services.
    chosen: Option<String>,
    at: Option<Registration>,
    /// The app that wants to know who sends.
    wants_key: Option<String>,
}

#[derive(Default)]
pub(crate) struct Unified {
    pub kept: Kept,
    /// Nothing on an iPhone, and before the system has said it.
    wakers: Option<Wakers>,
    trouble: Option<Trouble>,
    /// It makes no sense to ask again before somebody has done something.
    is_stuck: bool,
}

impl Unified {
    pub fn new(kept: Kept) -> Self {
        Self {
            kept,
            ..Self::default()
        }
    }

    pub fn by(&self) -> By {
        let Some(wakers) = &self.wakers else {
            return By::System;
        };
        let there = |app: &&String| wakers.distributors.iter().any(|own| own.app == **app);
        if let Some(app) = self.kept.chosen.as_ref().filter(there) {
            return By::App(app.clone());
        }
        if wakers.google {
            return By::System;
        }
        // Another one that is installed later doesn't take over.
        let before = self.kept.at.as_ref().map(|at| &at.app);
        match (before.filter(there), &wakers.distributors[..]) {
            (Some(app), _) => By::App(app.clone()),
            (None, [only]) => By::App(only.app.clone()),
            (None, []) => By::Nobody,
            (None, _) => By::Open,
        }
    }

    /// Somebody looks at the app, and may have done something elsewhere.
    pub fn found(&mut self, wakers: Wakers) {
        self.wakers = Some(wakers);
        self.is_stuck = false;
    }

    /// Without an app it is Google again.
    pub fn choose(&mut self, app: Option<String>) {
        self.kept.chosen = app;
        self.trouble = None;
        self.is_stuck = false;
    }

    /// What to register with. The same as last time, as long as the distributor knows it. `vapid`
    /// is the key of a server that could wake this phone.
    pub fn register(
        &mut self,
        app: &str,
        token: Option<String>,
        vapid: Option<String>,
    ) -> Option<Registration> {
        if self.is_stuck {
            return None;
        }
        if self.kept.at.is_none() {
            let wants_key = self.kept.wants_key.as_deref() == Some(app);
            if wants_key && vapid.is_none() {
                self.trouble = Some(Trouble::Unfit);
                self.is_stuck = true;
                return None;
            }
            let (app, vapid) = (app.to_owned(), vapid.filter(|_| wants_key));
            self.kept.at = token.map(|token| Registration { app, token, vapid });
        }
        self.kept.at.clone()
    }

    /// The key of the only server that can send here. Nothing if all of them can.
    pub fn only(&self) -> Option<&str> {
        self.kept.at.as_ref()?.vapid.as_deref()
    }

    /// The registration at an app that no longer wakes this phone.
    pub fn leave(&mut self, by: &By) -> Option<Registration> {
        // Nobody knows yet which app that is.
        self.wakers.as_ref()?;
        let is_other = |at: &mut Registration| !matches!(by, By::App(app) if *app == at.app);
        self.kept.at.take_if(is_other)
    }

    /// Nothing should come any more.
    pub fn end(&mut self) -> Option<Registration> {
        self.trouble = None;
        self.kept.at.take()
    }

    pub fn knows(&self, token: &str) -> bool {
        self.kept.at.as_ref().is_some_and(|at| at.token == token)
    }

    pub fn works(&mut self) {
        self.trouble = None;
    }

    /// The next try has to have another token, says the protocol. Returns whether that can be at
    /// once, because it will have what was missing.
    pub fn failed(&mut self, why: &str) -> bool {
        let before = self.kept.at.take();
        let asks = why == "VAPID_REQUIRED";
        if asks && let Some(before) = before.filter(|at| at.vapid.is_none()) {
            self.kept.wants_key = Some(before.app);
            self.trouble = None;
            self.is_stuck = false;
            return true;
        }
        self.trouble = match why {
            "ACTION_REQUIRED" => Some(Trouble::Waits),
            // It has got one, and isn't happy with it.
            _ if asks => Some(Trouble::Unfit),
            // It has no network, or doesn't know better itself.
            _ => None,
        };
        self.is_stuck = self.trouble.is_some();
        false
    }

    pub fn waking(&self, server: Option<Trouble>) -> Option<Waking> {
        let by = self.by();
        let server = server.filter(|_| matches!(by, By::App(_)));
        Some(Waking {
            wakers: self.wakers.clone()?,
            by,
            trouble: self.trouble.or(server),
        })
    }
}

pub(crate) fn is_address(text: &str) -> bool {
    text.len() <= LONGEST && (text.starts_with("https://") || text.starts_with("http://"))
}

/// What the settings say about it.
pub(crate) struct Waking {
    wakers: Wakers,
    by: By,
    trouble: Option<Trouble>,
}

impl Waking {
    pub const TITLE: &str = "What wakes Aulora";
    const GOOGLE: &str = "Google’s services";

    /// Whether there is anything to say. With Google's services alone nobody has to know.
    pub fn is_worth_a_row(&self) -> bool {
        !(self.wakers.google && self.wakers.distributors.is_empty())
    }

    /// Without any app that could do it.
    pub fn is_missing(&self) -> bool {
        self.by == By::Nobody
    }

    pub fn detail(&self) -> String {
        let By::App(app) = &self.by else {
            return match self.by {
                By::Nobody => {
                    "Install an app such as ntfy to be notified while Aulora is closed.".into()
                }
                By::Open => format!("Several apps can do it: {}", self.names()),
                _ => Self::GOOGLE.into(),
            };
        };
        let mut all = self.wakers.distributors.iter();
        let name = all.find(|own| own.app == *app);
        let name = name.map_or(app.as_str(), |own| own.name.as_str());
        match self.trouble {
            None => name.to_owned(),
            Some(Trouble::Waits) => format!("{name} waits for you. Open it, and then come back."),
            Some(Trouble::Unfit) => format!(
                "{name} asks for something that Aulora can’t do. Another app, such as ntfy, can \
                 wake it."
            ),
            Some(Trouble::Single) => format!(
                "{name} wakes Aulora for one server only, and that is another workspace’s. Another \
                 app, such as ntfy, can do it for all."
            ),
            Some(Trouble::Server) => {
                format!("This workspace’s server can’t wake phones through {name}.")
            }
            Some(Trouble::Refused) => format!(
                "This workspace’s server refuses the address that {name} gave. Whoever runs the \
                 server can allow it."
            ),
        }
    }

    fn names(&self) -> String {
        let all = self.wakers.distributors.iter();
        all.map(|own| own.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn options(&self) -> Vec<Choice> {
        let google = self.wakers.google.then(|| {
            let is_chosen = self.by == By::System;
            Choice::new(Self::GOOGLE, is_chosen, Action::WakeBy(None))
        });
        let apps = self.wakers.distributors.iter().map(|own| {
            let is_chosen = matches!(&self.by, By::App(app) if *app == own.app);
            let choose = Action::WakeBy(Some(own.app.clone()));
            Choice::new(&own.name, is_chosen, choose)
        });
        google.into_iter().chain(apps).collect()
    }

    pub fn pick(&self) -> Pick {
        Pick {
            title: Self::TITLE.into(),
            text: Some(
                "It hears that there is something new, and for which server. It never gets what \
                 people write."
                    .into(),
            ),
            options: self.options(),
        }
    }
}

impl Client {
    /// Which services and apps there are to wake this phone. Tell it at every start, and
    /// whenever the app comes to the front.
    pub fn can_be_woken_by(&mut self, wakers: Wakers, now: Now) -> Vec<Do> {
        self.reaches(now, |reach| reach.unified.found(wakers))
    }

    /// What a distributor says. Whatever has a token that isn't ours counts for nothing.
    pub fn distributor_said(&mut self, said: Said, now: Now) -> Vec<Do> {
        self.reaches(now, |reach| reach.said(said, now))
    }
}
