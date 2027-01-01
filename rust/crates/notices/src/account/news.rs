//! What is new: in the chat, in calls and meetings, on cards and in connected services.

use super::*;

/// How many reviews of the first answer are written down.
const LATE: usize = 50;

fn replied(root: &Message) -> Replied {
    let replies = root.replies.as_ref();
    replies.map_or((0, 0), |own| (own.count, own.last_at))
}

/// The thread of a notice that is over once this person has seen the mention in it.
fn mention_in(shown: &Shown) -> Option<&Id> {
    match &shown.place {
        Place::Thread { thread, .. } if shown.seq < 0 && shown.id.starts_with("message:") => {
            Some(thread)
        }
        _ => None,
    }
}

impl One {
    pub(super) fn say(
        &self,
        id: String,
        kind: Kind,
        reason: Reason,
        place: Place,
        what: What,
    ) -> Saying {
        Saying {
            id,
            kind,
            reason: Some(reason),
            place,
            who: None,
            what,
            at: i64::MAX,
            seq: 0,
            until: None,
            wake: None,
            give_up: 0,
        }
    }

    /// The app itself has something to say. The newest about a place replaces the older ones.
    /// Nothing if this person isn't in the workspace any more. Until the server has said
    /// whether they are, it waits.
    pub fn tell(&mut self, route: &str, title: &str, words: &str, cx: &mut Cx<'_>) {
        let account = cx.accounts.account(self.number);
        if account.is_none_or(|account| account.lists().standing() == Standing::Outside) {
            return;
        }
        let saying = self.own(route, title, words);
        self.sayings.retain(|one| one.id != saying.id);
        self.offer(saying, cx);
    }

    fn own(&self, route: &str, title: &str, words: &str) -> Saying {
        let place = Place::Own {
            route: route.to_owned(),
        };
        let what = What::Own(words::cut(title), words::cut(words));
        self.say(
            format!("{OWN}{route}"),
            Kind::Own,
            Reason::Mention,
            place,
            what,
        )
    }

    /// What [`One::tell`] would show at that moment, by this device's clock and by the server's.
    /// Nothing if it would show nothing. It changes nothing, and leaves out the pause between two
    /// sounds, because nobody knows what else comes then.
    pub fn later(
        &self,
        accounts: &dyn Host,
        shared: &Shared,
        route: &str,
        (title, words): (&str, &str),
        (at, server): (i64, i64),
    ) -> Option<Notice> {
        let account = accounts.account(self.number)?;
        let reason = Reason::Mention;
        let is_silent = account.lists().standing() == Standing::Outside
            || shared.settings.silences(reason, at, shared.zone)
            || !self.is_wanted(reason, None, server);
        let saying = (!is_silent).then(|| self.own(route, title, words))?;
        Some(self.notice_of(&saying, account, accounts, shared))
    }

    /// What the app said about this place doesn't hold any more, also if it still waits.
    pub fn take_back(&mut self, route: &str, cx: &mut Cx<'_>) {
        let id = format!("{OWN}{route}");
        self.sayings.retain(|one| one.id != id);
        self.hide(cx, |one| one.id == id);
    }

    pub(super) fn news(&mut self, channel: &Id, mut burst: Burst, window: Window, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(watched) = self.watched.get_mut(channel) else {
            return;
        };
        let (since, from) = (watched.since, watched.looked);
        let older = burst.add(window);
        // Access can have ended while this was on its way.
        let account = cx.accounts.account(self.number);
        let place =
            account.and_then(|own| Some((own.lists().channel(channel)?, own.unread(channel)?)));
        // Many can have come after one that names them. Until it is here, or would be too old,
        // nothing counts as looked at.
        if let (Some((_, counts)), Some((seq, at))) = (&place, older) {
            let named = burst.messages.iter();
            let named = named.filter(|one| one.seq > counts.read && names(one));
            let named = named.filter(|one| is_news(one, &self.me)).count();
            let is_missing = named < counts.mentions as usize;
            if is_missing && seq > from.max(counts.read) && at > since.max(server - FRESH) {
                burst.before = Some(seq);
                self.want(Question::News(channel.clone(), burst));
                return;
            }
        }
        let asked = watched.asking.take().unwrap_or(from);
        let newest = burst.messages.iter().map(|message| message.seq).max();
        watched.looked = from.max(asked).max(newest.unwrap_or(from));
        let Some((place, counts)) = place else {
            return;
        };
        let joined = place.joined || place.kind.is_direct();
        let known = from.max(counts.read);
        let mut fresh = vec![];
        for message in burst.messages {
            if message.seq <= known || message.at <= since || !is_news(&message, &self.me) {
                continue;
            }
            let reason = if message.mentions_me {
                Reason::Mention
            } else if message.mentions.everyone || message.mentions.here {
                Reason::Broadcast
            } else if joined {
                Reason::unnamed(place.kind.is_direct(), false)
            } else {
                continue;
            };
            if self.is_wanted(reason, Some(channel), server) {
                fresh.push((message, reason));
            } else if let Some(book) = &mut self.book {
                book.decide(&format!("message:{}", message.id), server);
                self.dirty = true;
            }
        }
        if fresh.len() > GROUP {
            self.many(channel, &fresh, cx);
            return;
        }
        for (message, reason) in fresh {
            let kind = if reason.is_unnamed() {
                Kind::Message
            } else {
                Kind::Mention
            };
            let place = Place::Channel {
                channel: channel.clone(),
                message: Some(message.id.clone()),
            };
            let id = format!("message:{}", message.id);
            let saying = Saying {
                who: Some(message.author.clone()),
                at: message.at,
                seq: message.seq,
                what: What::Message(Box::new(message)),
                ..self.say(id, kind, reason, place, What::Missed)
            };
            self.offer(saying, cx);
        }
    }

    /// One notice for all of these. It goes to the first of them.
    fn many(&mut self, channel: &Id, fresh: &[(Message, Reason)], cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let new: Vec<&(Message, Reason)> = fresh
            .iter()
            .filter(|(message, _)| {
                let id = format!("message:{}", message.id);
                let book = self.book.as_ref();
                book.is_some_and(|book| !book.is_decided(&id, server))
            })
            .collect();
        let (Some((first, _)), Some((last, reason))) = (new.first(), new.last()) else {
            return;
        };
        let named = new.iter().any(|(_, reason)| !reason.is_unnamed());
        let (kind, reason) = if named {
            (Kind::Mention, Reason::Mention)
        } else {
            (Kind::Message, *reason)
        };
        let place = Place::Channel {
            channel: channel.clone(),
            message: Some(first.id.clone()),
        };
        let id = format!("message:{}", last.id);
        let direct = |account: &dyn Known| {
            let channel = account.lists().channel(channel);
            channel.is_some_and(|own| own.kind.is_direct() && own.people.len() <= 2)
        };
        let direct = cx.accounts.account(self.number).is_some_and(direct);
        let saying = Saying {
            who: direct.then(|| last.author.clone()),
            at: last.at,
            seq: last.seq,
            ..self.say(id, kind, reason, place, What::Many(new.len()))
        };
        if let Some(book) = &mut self.book {
            for (message, _) in &new[..new.len() - 1] {
                book.decide(&format!("message:{}", message.id), server);
            }
        }
        self.offer(saying, cx);
    }

    pub(super) fn all_threads(&mut self, page: ThreadPage, cx: &mut Cx<'_>) {
        self.second.clone_from(&page.next);
        let behind = page.next.clone();
        self.threads = page.items;
        // Those after them can have gone too, or be others. As many as someone sees are asked for
        // again, and an answer for the list from before counts no more.
        let shown = self.older.as_ref().map(Vec::len);
        let asked = usize::from(self.is_loading_older());
        let wanted = self.renewing.take().map(|(_, wanted)| wanted);
        let wanted = shown.map_or(0, |shown| (shown + asked).max(wanted.unwrap_or(0)));
        self.pages += 1;
        self.todo.retain(|one| !matches!(one, Question::Older(..)));
        match page.next {
            Some(next) if wanted > 0 => {
                self.renewing = Some((vec![], wanted));
                self.want(Question::Older(next, self.pages));
            }
            next => {
                if let Some(older) = &mut self.older {
                    older.clear();
                }
                self.next = next;
            }
        }
        self.sort_older();
        let server = cx.server(self.number);
        let since = self.book.as_ref().map_or(server, |book| book.since);
        let from = self.threads_looked.unwrap_or(since.max(server - FRESH));
        let last = self.threads.iter().map(|one| replied(&one.root).1).max();
        self.threads_looked = Some(last.map_or(from, |last| last.max(from)));
        self.stirs += 1;
        self.threads_at = self.stirs;
        self.look_at_replies(from, cx);
        // Seen on another device.
        let seen = self.threads.iter().filter(|one| !one.mentioned);
        let seen: Vec<(Id, i64)> = seen.map(|one| (one.root.id.clone(), i64::MAX)).collect();
        self.hide_seen(&seen, cx);
        let shown = self.book.iter().flat_map(|book| &book.shown);
        let chase = shown.filter_map(|one| Some((mention_in(one)?.clone(), one.at)));
        let is_here = |thread: &Id| self.threads.iter().any(|one| one.root.id == *thread);
        self.chase = chase.filter(|(thread, _)| !is_here(thread)).collect();
        self.chasing = CHASE;
        self.look_behind(behind, from.max(self.behind_looked));
        // Any reply can be gone, also the last one of a thread that isn't in the list any more.
        self.look_for_deleted(|place| matches!(place, Place::Thread { .. }));
    }

    /// Takes away the notices of mentions in these threads, which came up to this time.
    fn hide_seen(&mut self, seen: &[(Id, i64)], cx: &mut Cx<'_>) {
        self.hide(cx, |one| {
            let mut seen = seen.iter();
            mention_in(one)
                .is_some_and(|thread| seen.any(|(own, until)| own == thread && one.at <= *until))
        });
    }

    /// Threads with a mention that nobody has seen come first, however old it is. So the last reply
    /// can be in a thread that isn't on the page. `next` is where that ends.
    fn look_behind(&mut self, next: Option<ThreadCursor>, from: i64) {
        let Some(mut next) = next else { return };
        if next.last.at <= from {
            if next.mentioned {
                // None of the others with a mention has news. Those without one begin with the latest.
                next.mentioned = false;
                next.last.at = i64::MAX;
            } else {
                // Nobody knows yet whether the mention in a notice was seen on another device. Then
                // its thread is among these, and its last reply isn't older than that.
                let oldest = self.chase.iter().map(|(_, at)| *at).min();
                if self.chasing == 0 || oldest.is_none_or(|oldest| next.last.at < oldest) {
                    return;
                }
                self.chasing -= 1;
            }
        }
        self.want(Question::Behind(next, from));
    }

    pub(super) fn behind(&mut self, page: &ThreadPage, from: i64, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        // Another mention can have come since the server made this page.
        let seen = page.items.iter().filter(|one| !one.mentioned);
        let seen = seen.map(|one| (one.root.id.clone(), replied(&one.root).1));
        self.hide_seen(&seen.collect::<Vec<_>>(), cx);
        let is_here = |thread: &Id| page.items.iter().any(|one| one.root.id == *thread);
        self.chase.retain(|(thread, _)| !is_here(thread));
        let mut asks = vec![];
        for one in &page.items {
            let last = replied(&one.root).1;
            self.behind_looked = self.behind_looked.max(last);
            if last > from && self.wants_replies(one, server) {
                asks.push((one.root.id.clone(), one.mentioned));
            }
        }
        for (thread, mentioned) in asks {
            // Only to announce them. What the list shows of it has a question of its own.
            self.turn += 1;
            let burst = Burst::default();
            self.want(Question::Thread(thread, from, mentioned, self.turn, burst));
        }
        self.look_behind(page.next.clone(), from);
    }

    fn wants_replies(&self, one: &Followed, server: i64) -> bool {
        let channel = Some(&one.root.channel);
        self.is_wanted(Reason::Message, channel, server)
            || one.mentioned && self.is_wanted(Reason::Mention, channel, server)
    }

    /// Asks for the replies after this time, and for the words that the list shows of a thread.
    /// Those of an older question, or of the thread as it was before, stay only until the answer.
    /// If nobody asks for them, they don't stay.
    fn look_at_replies(&mut self, from: i64, cx: &Cx<'_>) {
        let server = cx.server(self.number);
        let mut asks = vec![];
        let mut others = vec![];
        for one in self.threads.iter().chain(self.older.iter().flatten()) {
            let id = &one.root.id;
            let now = replied(&one.root);
            let wanted = self.wants_replies(one, server);
            let said = self.said.get(id);
            let is_same = said.is_some_and(|said| said.of == now && said.turn.is_some());
            let for_list = self.listed && !is_same && (one.mentioned || said.is_some());
            let is_asked = now.1 > from && wanted || for_list && asks.len() < WORDS;
            if is_asked {
                asks.push((id.clone(), one.mentioned));
            }
            if is_asked || said.is_some() && !is_same {
                // Fewer replies: what was said last can be the one that is gone.
                let is_less = said.is_some_and(|old| now.0 < old.of.0 || now.1 < old.of.1);
                let stays = self.listed && is_asked && !is_less;
                others.push((id.clone(), now, stays));
            }
        }
        for (thread, of, stays) in others {
            let old = self.said.remove(&thread);
            let message = old.and_then(|said| said.message).filter(|_| stays);
            let turn = None;
            self.said.insert(thread, LastSaid { of, turn, message });
        }
        for (thread, mentioned) in asks {
            self.turn += 1;
            if let Some(said) = self.said.get_mut(&thread) {
                said.turn = Some(self.turn);
            }
            // One that hasn't left is of no use any more, but nobody has heard yet of the replies
            // that it was to look for.
            let mut from = from;
            self.todo.retain(|one| match one {
                Question::Thread(own, since, ..) if *own == thread => {
                    from = from.min(*since);
                    false
                }
                _ => true,
            });
            let burst = Burst::default();
            self.want(Question::Thread(thread, from, mentioned, self.turn, burst));
        }
        let all = self.threads.iter().chain(self.older.iter().flatten());
        let there: Vec<&Id> = all.map(|one| &one.root.id).collect();
        self.said.retain(|thread, _| there.contains(&thread));
    }

    /// Each thread is there once, and as it was said last.
    fn sort_older(&mut self) {
        let mut known: Table<Id, ()> = Table::default();
        for one in &self.threads {
            known.insert(one.root.id.clone(), ());
        }
        if let Some(older) = &mut self.older {
            older.reverse();
            older.retain(|one| {
                let is_new = !known.contains_key(&one.root.id);
                known.insert(one.root.id.clone(), ());
                is_new
            });
            older.reverse();
        }
    }

    pub(super) fn older_threads(&mut self, page: ThreadPage, cx: &Cx<'_>) {
        // Nothing if the list was closed meanwhile.
        let Some(older) = &mut self.older else {
            return;
        };
        if let Some((mut found, wanted)) = self.renewing.take() {
            found.extend(page.items);
            if let Some(next) = page.next.clone().filter(|_| found.len() < wanted) {
                self.renewing = Some((found, wanted));
                self.want(Question::Older(next, self.pages));
                return;
            }
            *older = found;
        } else {
            older.extend(page.items);
        }
        self.next = page.next;
        self.sort_older();
        // Nothing of these is news.
        self.look_at_replies(i64::MAX, cx);
    }

    pub(super) fn thread(
        &mut self,
        view: ThreadView,
        mut burst: Burst,
        (from, mentioned, turn): (i64, bool, u32),
        cx: &mut Cx<'_>,
    ) {
        let server = cx.server(self.number);
        let root = view.root;
        let since = burst.since.unwrap_or(self.stirs);
        let account = cx.accounts.account(self.number);
        if account.is_none_or(|own| own.lists().channel(&root.channel).is_none()) {
            return;
        }
        let older = burst.add(view.replies);
        let mut news = burst.messages.iter().filter(|one| is_news(one, &self.me));
        // As in a channel. The time says whether there can be one that wasn't announced.
        if mentioned
            && !news.any(|one| one.mentions_me)
            && let Some((seq, _)) = older.filter(|(_, at)| *at > from.max(server - FRESH))
        {
            burst.before = Some(seq);
            self.want(Question::Thread(root.id, from, mentioned, turn, burst));
            return;
        }
        let news = burst.messages.into_iter();
        let news: Vec<Message> = news.filter(|one| is_news(one, &self.me)).collect();
        // What names this person comes before what only came last.
        let named = news.iter().rfind(|message| message.mentions_me);
        let message = named.or(news.last()).cloned();
        // Otherwise it was asked for again since, or the list comes and does that.
        let said = self.said.get_mut(&root.id);
        if let Some(said) = said.filter(|said| said.turn == Some(turn)) {
            said.message = message;
        }
        let mut fresh = vec![];
        for message in news.into_iter().filter(|message| message.at > from) {
            let reason = match message.mentions_me {
                // They have seen it elsewhere.
                true if !mentioned => continue,
                true => Reason::Mention,
                // That is enough. Nobody has to join a channel for one of its threads.
                false if view.following => Reason::Message,
                false => continue,
            };
            fresh.push((reason, message));
        }
        self.announce(&root.channel, fresh, since, cx);
    }

    /// Announces replies, if nothing has changed there since the question for them left. Otherwise
    /// any of them can be deleted by now, so the server is asked once more.
    fn announce(
        &mut self,
        channel: &Id,
        mut fresh: Vec<(Reason, Message)>,
        since: u32,
        cx: &mut Cx<'_>,
    ) {
        if !self.has_changed(channel, since) {
            for (reason, message) in fresh {
                self.reply(channel, reason, message, cx);
            }
            return;
        }
        let server = cx.server(self.number);
        let is_listed = self.threads_at > since;
        fresh.retain(|(reason, message)| {
            let id = format!("message:{}", message.id);
            let book = self.book.as_ref();
            let is_decided = book.is_some_and(|book| book.is_decided(&id, server));
            // They have seen it on another device meanwhile.
            let is_seen =
                |one: &Followed| Some(&one.root.id) == message.thread.as_ref() && !one.mentioned;
            let is_seen =
                is_listed && *reason == Reason::Mention && self.threads.iter().any(is_seen);
            !is_decided && !is_seen
        });
        for some in fresh.chunks(MAX_MESSAGES) {
            self.want(Question::Replies(channel.clone(), some.to_vec()));
        }
    }

    /// The server has said which of these replies are still there, and what they say now.
    pub(super) fn still_there(
        &mut self,
        channel: &Id,
        fresh: &[(Reason, Message)],
        there: &[Message],
        since: u32,
        cx: &mut Cx<'_>,
    ) {
        for (reason, old) in fresh {
            let now = there.iter().find(|one| one.id == old.id);
            if let Some(now) = now.filter(|one| one.deleted_at.is_none()) {
                self.reply(channel, *reason, now.clone(), cx);
            }
        }
        // Nobody asks a third time before they are announced, or a busy channel would never end that.
        if self.has_changed(channel, since) {
            self.look_for_deleted(|place| matches!(place, Place::Thread { .. }));
        }
    }

    /// Replies in threads that this person has nothing to do with. Of each thread the newest,
    /// and not more than a few.
    pub(super) fn loose_replies(
        &mut self,
        channel: &Id,
        replies: LooseReplies,
        since: u32,
        cx: &mut Cx<'_>,
    ) {
        // They may have chosen something else meanwhile.
        let Some(looked) = self.loose.get_mut(channel) else {
            return;
        };
        *looked = Some(looked.unwrap_or(0).max(replies.seq));
        let mut newest: Table<Id, Message> = Table::default();
        for message in replies.messages {
            if let Some(thread) = message
                .thread
                .clone()
                .filter(|_| is_news(&message, &self.me))
            {
                newest.insert(thread, message);
            }
        }
        let mut newest: Vec<(Id, Message)> = newest.into_iter().collect();
        sort(&mut newest, |(_, a), (_, b)| a.seq < b.seq);
        let first = newest.len().saturating_sub(GROUP);
        let fresh = newest.drain(first..);
        let fresh = fresh.map(|(_, message)| (Reason::Message, message));
        self.announce(channel, fresh.collect(), since, cx);
    }

    fn reply(&mut self, channel: &Id, reason: Reason, message: Message, cx: &mut Cx<'_>) {
        let Some(thread) = message.thread.clone() else {
            return;
        };
        let place = Place::Thread {
            channel: channel.clone(),
            thread,
            message: Some(message.id.clone()),
        };
        let id = format!("message:{}", message.id);
        let saying = Saying {
            who: Some(message.author.clone()),
            at: message.at,
            // Negative if it is over once this person has seen the thread.
            seq: if message.mentions_me { -1 } else { 0 },
            what: What::Message(Box::new(message)),
            ..self.say(id, Kind::Thread, reason, place, What::Missed)
        };
        self.offer(saying, cx);
    }

    pub(super) fn all_calls(&mut self, calls: Option<Calls>, cx: &mut Cx<'_>) {
        let Some(calls) = calls else { return };
        // Whoever can't see a call any more didn't miss it.
        let there: Vec<Id> = calls.calls.iter().map(|call| call.id.clone()).collect();
        self.calls.retain(|id, _| there.contains(id));
        self.rung.retain(|id, _| there.contains(id));
        self.end_rings(cx, |call| there.iter().all(|own| own.as_str() != call));
        for call in calls.calls {
            let id = call.id.clone();
            self.call(&id, Some(call), cx);
        }
    }

    pub(super) fn call(&mut self, id: &Id, call: Option<Call>, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let server = cx.server(self.number);
        let old = self.calls.remove(id);
        // A late answer of an older time.
        let call = match (call, &old) {
            (Some(new), Some(old)) if new.version < old.version => Some(old.clone()),
            (call, _) => call,
        };
        let over = call
            .as_ref()
            .is_none_or(|call| call.status == CallStatus::Ended);
        let rings = !over
            && call
                .as_ref()
                .is_some_and(|own| own.ringing.contains(&self.me));
        let inside = call.as_ref().is_some_and(|call| {
            let mut all = call.participants.iter();
            all.any(|one| one.user == self.me)
        });
        if !rings {
            self.end_rings(cx, |call| call == id.as_str());
        }
        if inside {
            self.rung.remove(id);
        } else if over {
            let rung = self.rung.remove(id).is_some();
            let declined = self.declined.remove(id).is_some();
            if let Some(call) = call.as_ref().or(old.as_ref()).filter(|_| rung && !declined) {
                self.missed(call, cx);
            }
        } else if let Some(call) = call.as_ref().filter(|_| rings) {
            self.rung.get_or(id.clone(), || server);
            self.ring(call, cx);
        } else if self
            .rung
            .get(id)
            .is_some_and(|since| server - since < RING_MS - 2_000)
        {
            // It stopped before its time and goes on without them: they declined it on
            // another device.
            self.rung.remove(id);
        }
        if let Some(call) = call.filter(|_| !over) {
            self.calls.insert(id.clone(), call);
        }
    }

    /// The rings of these calls are over, also those that still wait to be shown.
    pub(super) fn end_rings(&mut self, cx: &mut Cx<'_>, is_over: impl Fn(&str) -> bool) {
        let is_gone = |id: &str| id.strip_prefix("ring:").is_some_and(&is_over);
        for saying in self.sayings.extract_if(.., |one| is_gone(&one.id)) {
            done(&saying, Outcome::Nothing, cx.step);
        }
        self.hide(cx, |one| is_gone(&one.id));
    }

    fn ring(&mut self, call: &Call, cx: &mut Cx<'_>) {
        let place = Place::Call {
            call: call.id.clone(),
            channel: call.channel.clone(),
        };
        let id = format!("ring:{}", call.id);
        let saying = Saying {
            who: Some(call.initiator.clone()),
            until: Some(cx.now.unix + RING_MS),
            ..self.say(id, Kind::Ring, Reason::Call, place, What::Ring(call.kind))
        };
        self.offer(saying, cx);
    }

    fn missed(&mut self, call: &Call, cx: &mut Cx<'_>) {
        let place = match &call.channel {
            Some(channel) => Place::Channel {
                channel: channel.clone(),
                message: None,
            },
            None => Place::Call {
                call: call.id.clone(),
                channel: None,
            },
        };
        let id = format!("missed:{}", call.id);
        let saying = Saying {
            who: Some(call.initiator.clone()),
            ..self.say(id, Kind::MissedCall, Reason::Mention, place, What::Missed)
        };
        self.offer(saying, cx);
    }

    pub fn decline(&mut self, call: &Id, cx: &mut Cx<'_>) {
        self.declined.insert(call.clone(), ());
        let id = format!("ring:{call}");
        self.hide(cx, |one| one.id == id);
    }

    pub(super) fn all_meetings(&mut self, all: Option<Meetings>, cx: &mut Cx<'_>) {
        let Some(all) = all else { return };
        let there: Vec<Id> = all.meetings.iter().map(|one| one.id.clone()).collect();
        let known: Vec<Id> = self.meetings.keys().cloned().collect();
        for id in known.iter().filter(|id| !there.contains(*id)) {
            self.meeting(id, None, false, cx);
        }
        for meeting in all.meetings {
            let id = meeting.id.clone();
            self.meeting(&id, Some(meeting), false, cx);
        }
        let mut doors: Table<Id, Vec<Waiting>> = Table::default();
        for one in all.waiting {
            doors.get_or(one.meeting.clone(), Vec::new).push(one);
        }
        for id in self.knocks.keys() {
            doors.get_or(id.clone(), Vec::new);
        }
        for (id, waiting) in doors {
            self.knocks(&id, waiting, cx);
        }
    }

    /// `live` is false for everything that was there before.
    pub(super) fn meeting(&mut self, id: &Id, new: Option<Meeting>, live: bool, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let server = cx.server(self.number);
        let old = self.meetings.remove(id);
        // What was said about it before doesn't hold any more.
        let still = new.as_ref().and_then(|new| match new.status {
            MeetingStatus::Open => Some(format!("meeting:{id}:open")),
            MeetingStatus::Scheduled => Some(format!("meeting:{id}:{}", new.starts_at)),
            MeetingStatus::Cancelled => Some(format!("meeting:{id}:cancelled")),
            MeetingStatus::Ended => None,
        });
        let start = format!("meeting:{id}:");
        self.hide(cx, |one| {
            one.id.starts_with(&start) && Some(&one.id) != still.as_ref()
        });
        let Some(new) = new else { return };
        let by_others = new.invited && new.created_by != self.me;
        let (key, what, at) = match new.status {
            MeetingStatus::Open if new.invited => {
                let at = if live { server } else { new.opens_at };
                ("open".to_owned(), What::Opened(Box::new(new.clone())), at)
            }
            MeetingStatus::Scheduled if live && by_others => {
                let what = match &old {
                    Some(old) if !old.invited => What::Planned(Box::new(new.clone())),
                    Some(old) if old.starts_at != new.starts_at => {
                        What::Moved(Box::new(new.clone()))
                    }
                    Some(_) => {
                        self.meetings.insert(id.clone(), new);
                        return;
                    }
                    None => What::Planned(Box::new(new.clone())),
                };
                (new.starts_at.to_string(), what, server)
            }
            MeetingStatus::Cancelled if live && by_others => {
                let what = What::Cancelled(Box::new(new.clone()));
                ("cancelled".to_owned(), what, server)
            }
            MeetingStatus::Scheduled | MeetingStatus::Open => {
                self.meetings.insert(id.clone(), new);
                return;
            }
            MeetingStatus::Cancelled | MeetingStatus::Ended => return,
        };
        let goes_on = matches!(new.status, MeetingStatus::Scheduled | MeetingStatus::Open);
        let inside = new.call.as_ref().and_then(|call| self.calls.get(call));
        let inside = inside.is_some_and(|call| {
            let mut all = call.participants.iter();
            all.any(|one| one.user == self.me)
        });
        if goes_on {
            self.meetings.insert(id.clone(), new);
        }
        let place = Place::Meeting {
            meeting: id.clone(),
        };
        let id = format!("meeting:{id}:{key}");
        if inside {
            self.decide(&id, server);
            return;
        }
        let saying = Saying {
            at,
            ..self.say(id, Kind::Meeting, Reason::Mention, place, what)
        };
        self.offer(saying, cx);
    }

    pub(super) fn knocks(&mut self, meeting: &Id, waiting: Vec<Waiting>, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let waiting: Vec<Waiting> = waiting
            .into_iter()
            .filter(|one| one.kind == WaitingKind::Knock && one.state == WaitingState::Waiting)
            .collect();
        let there: Vec<String> = waiting.iter().map(knock).collect();
        let start = format!("knock:{meeting}:");
        self.hide(cx, |one| {
            one.id.starts_with(&start) && !there.contains(&one.id)
        });
        let title = self.meetings.get(meeting).map(|own| own.title.clone());
        for one in &waiting {
            let place = Place::Meeting {
                meeting: meeting.clone(),
            };
            let what = What::Knocks(title.clone().unwrap_or_default());
            let saying = Saying {
                who: Some(one.user.clone()),
                at: one.requested_at,
                ..self.say(knock(one), Kind::Knock, Reason::Mention, place, what)
            };
            self.offer(saying, cx);
        }
        if waiting.is_empty() {
            self.knocks.remove(meeting);
        } else {
            self.knocks.insert(meeting.clone(), waiting);
        }
    }

    pub(super) fn card(&mut self, deed: Deed, notice: Option<OnCard>, cx: &mut Cx<'_>) {
        let Some(notice) = notice else { return };
        cx.step.changed = true;
        let id = format!("card:{}", notice.card);
        let place = Place::Card {
            board: Some(notice.board),
            card: notice.card.clone(),
        };
        // It may have another title by now.
        self.want(Question::Cards(vec![notice.card]));
        let reason = match deed {
            Deed::Commented => Reason::Follow,
            _ => Reason::Mention,
        };
        let saying = Saying {
            who: Some(notice.actor),
            ..self.say(id, Kind::Card, reason, place, What::Card(deed, None))
        };
        self.offer(saying, cx);
    }

    pub(super) fn forget_card(&mut self, card: &Id, cx: &mut Cx<'_>) {
        self.cards.remove(card);
        let id = format!("card:{card}");
        self.sayings.retain(|one| one.id != id);
        self.forget_subject(card);
        self.hide(cx, |one| one.id == id);
    }

    /// The queue can be that of another GitHub account from now on. What waits there already is no
    /// news.
    pub(super) fn other_queue(&mut self) {
        self.requested = None;
        // What is on its way was asked for the account before.
        let old = self.asks.iter().filter_map(|(ticket, asked)| {
            matches!(asked, Asked::Own(Question::Queue, _)).then_some(*ticket)
        });
        if let (Some(last), Some(at)) = (old.max(), Question::Queue.whole()) {
            self.newest[at] = last + 1;
        }
        if self.asked_queue {
            self.want(Question::Queue);
        }
    }

    /// Whether the server hasn't said yet which accounts are connected.
    pub(super) fn asks_whose(&self) -> bool {
        let is_it = |one: &Question| *one == Question::Connections;
        let mut asks = self.asks.values();
        self.todo.iter().any(is_it)
            || asks.any(|one| matches!(one, Asked::Own(one, _) if is_it(one)))
    }

    pub(super) fn all_reviews(&mut self, queue: Queue, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let items = queue.items;
        self.queue = Some(items.clone());
        // The same can be there for another reason too, such as because it is assigned to them.
        // Only this one is announced.
        let mut items = items;
        items.retain(|one| one.reason == github::Reason::ReviewRequested);
        let there: Vec<String> = items.iter().map(|one| review(&one.item)).collect();
        self.hide(cx, |one| {
            one.id.starts_with("review:") && !there.contains(&one.id)
        });
        // Whoever is asked again later hears of it again.
        if let Some(book) = &mut self.book {
            let gone = |id: &str| id.starts_with("review:") && !there.iter().any(|own| own == id);
            book.decided.retain(|(id, _)| !gone(id));
        }
        // What the book forgets isn't new for that, however many there are.
        let before = mem::take(&mut self.requested);
        self.requested = queue.synced_at.map(|_| there);
        for (at, one) in items.into_iter().enumerate() {
            let id = review(&one.item);
            let Some(before) = &before else {
                // Only the first answer tells what was there before. A push for one of the newest
                // can still come.
                if at < LATE {
                    self.decide(&id, server);
                }
                continue;
            };
            if before.contains(&id) {
                continue;
            }
            if self.choices.no_reviews() {
                self.decide(&id, server);
                continue;
            }
            let place = Place::Review {
                repository: one.item.repository.clone(),
                number: one.item.number,
            };
            let what = What::Review(Box::new(one));
            let saying = self.say(id, Kind::Review, Reason::Mention, place, what);
            self.offer(saying, cx);
        }
    }

    pub(super) fn all_connections(&mut self, all: Vec<Connection>, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let first = self.connections.is_none();
        let github = |all: &[Connection]| {
            let own = all.iter().find(|one| one.service == Service::Github);
            own.and_then(|one| one.id.clone())
        };
        let before = self.connections.as_deref().map(github);
        if before.is_some_and(|before| before != github(&all)) {
            self.queue = None;
            self.hide(cx, |one| one.id.starts_with("review:"));
            self.other_queue();
        }
        let there: Vec<String> = all.iter().filter_map(lost).collect();
        self.hide(cx, |one| {
            one.id.starts_with("connection:") && !there.contains(&one.id)
        });
        for one in &all {
            let Some(id) = lost(one) else { continue };
            if first || self.choices.no_connections() {
                self.decide(&id, server);
                continue;
            }
            let what = What::Lost(one.service);
            let place = Place::Connections;
            let saying = self.say(id, Kind::Connection, Reason::Mention, place, what);
            self.offer(saying, cx);
        }
        self.connections = Some(all);
    }
}
