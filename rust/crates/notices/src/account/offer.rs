//! Whether something is announced, and with which words.

use super::*;

impl One {
    pub(super) fn decide(&mut self, id: &str, server: i64) {
        if let Some(book) = &mut self.book {
            book.decide(id, server);
            self.dirty = true;
        }
    }

    /// Whether the choices for this place, and Do Not Disturb, let it through.
    pub(super) fn is_wanted(&self, reason: Reason, channel: Option<&Id>, server: i64) -> bool {
        self.choices.effective(channel, server).wants(reason) && !self.choices.disturbs(reason)
    }

    /// Shows it, unless there is a reason not to. This is the only way to a notice.
    pub(super) fn offer(&mut self, mut saying: Saying, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        if saying.give_up == 0 {
            saying.give_up = cx.now.ticks + NAMELESS;
            // Something that happens now has no time of its own.
            saying.at = saying.at.min(server);
        }
        if saying.until.is_some_and(|until| until <= cx.now.unix) {
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        // A push has to be answered soon, and the server decided about it already.
        let account = cx.accounts.account(self.number);
        let listed = account.is_some_and(|account| account.lists().me().is_some());
        let waits = saying.reason.is_some() && !(listed && self.choices.is_known());
        let Some(book) = self.book.as_ref().filter(|_| !waits) else {
            self.sayings.push(saying);
            return;
        };
        if !self.is_open(&saying, cx) {
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        if book.is_decided(&saying.id, server) {
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        let channel = saying.place.channel();
        let wanted = saying
            .reason
            .is_none_or(|reason| self.is_wanted(reason, channel, server));
        let at_all = saying.reason.unwrap_or(match saying.kind {
            Kind::Ring => Reason::Call,
            _ => Reason::Mention,
        });
        let shared = &cx.shared;
        let quiet = shared.settings.silences(at_all, cx.now.unix, shared.zone);
        let old = saying.reason.is_some() && saying.at < book.since.max(server - FRESH);
        if !wanted || quiet || old || self.is_front(&saying.place, cx) {
            self.decide(&saying.id, server);
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        if cx.now.ticks < saying.give_up && self.waits_for_words(&saying, cx) {
            self.sayings.push(saying);
            return;
        }
        self.show(&saying, cx);
    }

    /// How it stands with the ring of this call, for a log. It names nobody.
    pub fn ring_state(&self, call: &Id, server: i64) -> String {
        let id = format!("ring:{call}");
        let (heard, book) = (self.calls.get(call), self.book.as_ref());
        let channel = heard.and_then(|call| call.channel.as_ref());
        let shown = |book: &Book| book.shown.iter().any(|one| one.id == id);
        let all = [
            ("heard", heard.is_some()),
            ("store", book.is_some()),
            ("choices", self.choices.is_known()),
            ("wanted", self.is_wanted(Reason::Call, channel, server)),
            ("waits", self.sayings.iter().any(|one| one.id == id)),
            (
                "decided",
                book.is_some_and(|book| book.is_decided(&id, server)),
            ),
            ("shown", book.is_some_and(shown)),
        ];
        let words = all.map(|(what, is_so)| format!("{what}={is_so}"));
        words.join(" ")
    }

    /// Whether someone may still see it. A channel that isn't in the lists is gone, unless
    /// the lists aren't here yet and the server has just answered.
    fn is_open(&self, saying: &Saying, cx: &Cx<'_>) -> bool {
        let Some(account) = cx.accounts.account(self.number) else {
            return false;
        };
        let known = account.lists().me().is_some();
        match saying.place.channel() {
            Some(channel) if known || saying.wake.is_none() => {
                account.lists().channel(channel).is_some()
            }
            _ => true,
        }
    }

    /// This person, if a title has to say their name and it isn't here.
    pub(super) fn unnamed(&self, accounts: &dyn Host) -> Option<Id> {
        let account = accounts.account(self.number)?;
        let is_named = account.lists().name_of(account.user()).is_some();
        (!is_named && !beside(accounts, account).is_empty()).then(|| account.user().clone())
    }

    /// Asks for the names in it and for a card's title, if they aren't here.
    fn waits_for_words(&self, saying: &Saying, cx: &mut Cx<'_>) -> bool {
        let title = match (&saying.what, &saying.place) {
            (What::Card(_, None), Place::Card { card, .. }) => !self.cards.contains_key(card),
            _ => false,
        };
        let account = cx.accounts.account(self.number);
        let who = saying.who.as_ref();
        let who = who.filter(|who| account.is_some_and(|account| is_nameless(account, who)));
        let mut nameless: Vec<Id> = who.cloned().into_iter().collect();
        nameless.extend(self.unnamed(&*cx.accounts));
        let waits = title || !nameless.is_empty();
        if !nameless.is_empty() {
            let dos = cx.accounts.ask_names(self.number, nameless);
            cx.step.dos.extend(dos);
        }
        waits
    }

    fn show(&mut self, saying: &Saying, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let mut notice = self.notice_of(saying, account, &*cx.accounts, cx.shared);
        let ticks = cx.now.ticks;
        let rests = |last: u64| ticks < last + HUSH;
        let is_ring = notice.cue == Some(Cue::Ring);
        if !is_ring && cx.shared.last_cue.is_some_and(rests) {
            notice.cue = None;
        }
        if notice.cue.is_some() {
            cx.shared.last_cue = Some(ticks);
        }
        self.decide(&saying.id, server);
        if let Some(book) = &mut self.book {
            book.show(Shown {
                id: saying.id.clone(),
                place: saying.place.clone(),
                at: saying.at,
                seq: saying.seq,
                until: saying.until,
            });
        }
        done(saying, Outcome::Shown(Box::new(notice.clone())), cx.step);
        cx.step.shows.push(notice);
    }

    /// How it looks and sounds, by what someone chose. It changes nothing.
    pub(super) fn notice_of(
        &self,
        saying: &Saying,
        account: &dyn Known,
        accounts: &dyn Host,
        shared: &Shared,
    ) -> Notice {
        let (said, when) = self.words_of(saying, account);
        let settings = &shared.settings;
        let name = whose(accounts, account);
        let (title, body) = said.within(settings.content, saying.kind, name.as_deref());
        let cue = match (saying.kind, saying.reason) {
            (Kind::Ring, _) => Cue::Ring,
            (_, Some(Reason::Message | Reason::Direct | Reason::Follow))
            | (Kind::Message, None) => Cue::Message,
            _ => Cue::Mention,
        };
        let cue = settings.sounds.has(cue).then_some(cue);
        let group = match (&saying.place, saying.place.channel()) {
            (Place::Thread { thread, .. }, _) => format!("thread:{thread}"),
            (_, Some(channel)) => format!("channel:{channel}"),
            _ => saying.id.split(':').next().unwrap_or_default().to_owned(),
        };
        Notice {
            id: format!("{}{}", self.prefix, saying.id),
            account: self.number,
            kind: saying.kind,
            place: saying.place.clone(),
            title,
            body,
            when: when.filter(|_| settings.content == crate::Content::Full),
            group: format!("{}{group}", self.prefix),
            cue,
            until: saying.until,
        }
    }

    fn words_of(&self, saying: &Saying, account: &dyn Known) -> (Said, Option<i64>) {
        let who = saying.who.as_ref();
        let who = who.map_or("Someone", |who| name(account, who));
        let thread = matches!(saying.place, Place::Thread { .. });
        let place = saying.place.channel();
        let place = place.and_then(|channel| words::place(account, channel, thread));
        let from = words::from(who, place.as_deref());
        let hidden = |title: String, body: String, plain: String| Said {
            plain: (title.clone(), plain),
            title,
            body,
        };
        // A title of a meeting or a card is content too.
        let named = |title: &str, rest: &str, thing: &str| Said {
            title: format!("{title} {rest}"),
            body: String::new(),
            plain: (format!("{thing} {rest}"), String::new()),
        };
        let mut when = None;
        let said = match &saying.what {
            What::Message(message) => {
                let plain = match saying.kind {
                    _ if message.mentions_me => "Mentioned you",
                    Kind::Thread => "New reply",
                    _ => "New message",
                };
                hidden(from, words::text(message), plain.into())
            }
            What::Many(count) => {
                let title = match (&saying.who, place) {
                    (None, Some(place)) => place,
                    _ => from,
                };
                Said::open(title, format!("{count} new messages"))
            }
            What::Ring(kind) => {
                let kind = match kind {
                    CallKind::Voice => "Voice call",
                    CallKind::Video => "Video call",
                };
                let place = place.map(|place| format!("{kind} in {place}"));
                let body = place.unwrap_or_else(|| kind.to_owned());
                Said::open(format!("{who} is calling"), body)
            }
            What::Missed => {
                let place = place.map(|place| format!("In {place}"));
                Said::open(words::deed(who, Deed::Missed), place.unwrap_or_default())
            }
            What::Planned(meeting) => {
                when = Some(meeting.starts_at);
                let mut said = named(&meeting.title, "is planned", "A meeting");
                said.body = "You are invited.".into();
                said.plain.1.clone_from(&said.body);
                said
            }
            What::Moved(meeting) => {
                when = Some(meeting.starts_at);
                named(&meeting.title, "has another time", "A meeting")
            }
            What::Opened(meeting) => {
                let mut said = named(&meeting.title, "is open", "A meeting");
                said.body = "You can join now.".into();
                said.plain.1.clone_from(&said.body);
                said
            }
            What::Cancelled(meeting) => named(&meeting.title, "is cancelled", "A meeting"),
            What::Meeting(meeting) => named(&meeting.title, "has news", "A meeting"),
            What::Knocks(title) => {
                let body = format!("They wait at the door of {title}.");
                let plain = "They wait at the door of a meeting.".to_owned();
                let body = if title.is_empty() {
                    plain.clone()
                } else {
                    body
                };
                hidden(format!("{who} wants to join"), body, plain)
            }
            What::Card(deed, title) => {
                let known = match &saying.place {
                    Place::Card { card, .. } => self.cards.get(card),
                    _ => None,
                };
                let title = title.as_ref().or(known.map(|card| &card.title));
                let title = title.map(|title| words::cut(title));
                let title = title.unwrap_or_default();
                hidden(words::deed(who, *deed), title, String::new())
            }
            What::SomeCard(title) => {
                let title = words::cut(title);
                hidden("There is news on a card".into(), title, String::new())
            }
            What::Review(one) => {
                let item = &one.item;
                let body = format!("{}#{}: {}", item.repository, item.number, item.title);
                let title = words::waits(one.reason).to_owned();
                hidden(title, words::cut(&body), String::new())
            }
            What::Lost(service) => {
                let service = words::service(*service);
                let title = format!("{service} has to be connected again");
                Said::open(title, "Open the settings to connect it.".into())
            }
            // Nobody knows here how much of it is private, so without everything it is all.
            What::Own(title, words) => Said {
                title: title.clone(),
                body: words.clone(),
                plain: ("Something waits for you".into(), String::new()),
            },
        };
        (said, when)
    }
}

/// The other accounts of this app.
fn others<'a>(accounts: &'a dyn Host, own: &dyn Known) -> Vec<&'a dyn Known> {
    let all = accounts.numbers().into_iter();
    let all = all.filter_map(|number| accounts.account(number));
    all.filter(|other| (other.host(), other.user()) != (own.host(), own.user()))
        .collect()
}

/// Other people who are signed in to the same server here.
fn beside<'a>(accounts: &'a dyn Host, own: &dyn Known) -> Vec<&'a dyn Known> {
    let mut all = others(accounts, own);
    all.retain(|other| other.host() == own.host());
    all
}

fn called(account: &dyn Known) -> Option<&str> {
    account.lists().name_of(account.user())
}

/// Which account a notice is of. Nothing if there is only one. The workspace says it, unless two
/// people here are in it.
fn whose(accounts: &dyn Host, account: &dyn Known) -> Option<String> {
    if others(accounts, account).is_empty() {
        return None;
    }
    let workspace = account.name();
    let beside = beside(accounts, account);
    if beside.is_empty() {
        return Some(workspace.to_owned());
    }
    let id = account.user();
    let person = match called(account) {
        Some(name) if beside.iter().any(|other| called(*other) == Some(name)) => {
            format!("{name}, {id}")
        }
        Some(name) => name.to_owned(),
        // The server hasn't said it in time.
        None => id.to_string(),
    };
    Some(format!("{workspace} ({person})"))
}
