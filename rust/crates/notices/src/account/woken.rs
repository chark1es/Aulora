//! Pushes on a phone. They carry no content, so the server is asked what one was about.

use super::*;

/// Whether this notice is about that. The server takes back what was said of a meeting before it
/// says that it is cancelled, and that word stays.
fn is_over(shown: &Shown, gone: &GoneNotice) -> bool {
    let subject = &gone.subject;
    match (&shown.place, gone.kind) {
        (Place::Channel { message, .. } | Place::Thread { message, .. }, NoticeKind::Message) => {
            message.as_ref() == Some(subject)
        }
        (_, NoticeKind::Ring) => shown.id == format!("ring:{subject}"),
        (_, NoticeKind::MissedCall) => shown.id == format!("missed:{subject}"),
        (Place::Meeting { meeting }, NoticeKind::Meeting) => {
            meeting == subject && !shown.id.ends_with(":cancelled")
        }
        (Place::Card { card, .. }, NoticeKind::Card) => card == subject,
        // Nobody takes these back this way.
        _ => false,
    }
}

impl One {
    /// Asks what a push was about. It needs no live connection.
    pub fn woken(&mut self, wake: Option<Id>, cx: &mut Cx<'_>) {
        let question = GetWake { wake: wake.clone() };
        match cx.accounts.ask(self.number, &question) {
            Some((ticket, dos)) => {
                cx.step.dos.extend(dos);
                self.asks.insert(ticket, Asked::Wake(wake));
            }
            None => cx.step.woken.push((wake, Outcome::Unreachable)),
        }
    }

    /// A silent push, or somebody comes back to the app. What the system still shows may have been
    /// read on another device, or taken back.
    pub fn hushed(&mut self, wake: Option<Id>, cx: &mut Cx<'_>) {
        match cx.accounts.ask(self.number, &SeenNotices {}) {
            Some((ticket, dos)) => {
                cx.step.dos.extend(dos);
                self.asks.insert(ticket, Asked::Hush(wake));
            }
            // It is asked again when somebody opens the app.
            None => cx.step.woken.push((wake, Outcome::Nothing)),
        }
    }

    /// Asks the same as soon as there is a connection.
    pub fn look_at_over(&mut self) {
        self.want(Question::Over);
    }

    /// Takes away what is over. That needs the book, so before it is here it waits.
    pub(super) fn end_over(&mut self, cx: &mut Cx<'_>) {
        if self.book.is_none() {
            return;
        }
        let Over { notices, wakes } = mem::take(&mut self.over);
        self.hide(cx, |one| notices.iter().any(|gone| is_over(one, gone)));
        let wakes = wakes.into_iter();
        cx.step
            .woken
            .extend(wakes.map(|wake| (wake, Outcome::Nothing)));
    }

    pub(super) fn woken_by(
        &mut self,
        wake: Option<Id>,
        answer: &Result<String, Failure>,
        cx: &mut Cx<'_>,
    ) {
        let found = match answer {
            Ok(text) => read::<Option<Woken>>(text).flatten(),
            Err(failure) => {
                cx.step.woken.push((wake, unreached(failure)));
                return;
            }
        };
        let Some(woken) = found else {
            cx.step.woken.push((wake, Outcome::Nothing));
            return;
        };
        let number = self.number;
        let subject = woken.subject.clone();
        let accounts = &mut *cx.accounts;
        let asked = match woken.kind {
            NoticeKind::Message => {
                let messages = vec![subject];
                accounts.ask(number, &MessagesById { messages })
            }
            NoticeKind::Ring | NoticeKind::MissedCall => {
                accounts.ask(number, &GetCall { call: subject })
            }
            NoticeKind::Meeting => accounts.ask(number, &GetMeeting { meeting: subject }),
            NoticeKind::Card => accounts.ask(number, &board::GetCard { card: subject }),
            NoticeKind::Review => accounts.ask(number, &github::GetWaiting { entry: subject }),
            NoticeKind::Connection => accounts.ask(number, &Connections {}),
            // These wake nobody.
            NoticeKind::File => {
                cx.step.woken.push((wake, Outcome::Nothing));
                return;
            }
        };
        match asked {
            Some((ticket, dos)) => {
                cx.step.dos.extend(dos);
                self.asks
                    .insert(ticket, Asked::About(wake, Box::new(woken)));
            }
            None => cx.step.woken.push((wake, Outcome::Unreachable)),
        }
    }

    pub(super) fn woken_about(
        &mut self,
        wake: Option<Id>,
        woken: &Woken,
        answer: &Result<String, Failure>,
        cx: &mut Cx<'_>,
    ) {
        let saying = match answer {
            Ok(text) => self.about(woken, text, cx),
            Err(failure) => {
                cx.step.woken.push((wake, unreached(failure)));
                return;
            }
        };
        match saying {
            Some(saying) => {
                let saying = Saying {
                    reason: None,
                    at: woken.at,
                    wake: Some(wake),
                    ..saying
                };
                self.offer(saying, cx);
            }
            None => cx.step.woken.push((wake, Outcome::Nothing)),
        }
    }

    /// Nothing if it is over, or nobody may see it any more.
    fn about(&self, woken: &Woken, text: &str, cx: &Cx<'_>) -> Option<Saying> {
        let subject = &woken.subject;
        let reason = Reason::Mention;
        match woken.kind {
            NoticeKind::Message => {
                let message = read::<Vec<Message>>(text)?.into_iter().next()?;
                if !is_news(&message, &self.me) {
                    return None;
                }
                let (channel, own) = (message.channel.clone(), Some(message.id.clone()));
                let (kind, place) = match message.thread.clone() {
                    Some(thread) => {
                        let place = Place::Thread {
                            channel,
                            thread,
                            message: own,
                        };
                        (Kind::Thread, place)
                    }
                    None => {
                        let kind = if message.mentions_me {
                            Kind::Mention
                        } else {
                            Kind::Message
                        };
                        let place = Place::Channel {
                            channel,
                            message: own,
                        };
                        (kind, place)
                    }
                };
                let id = format!("message:{}", message.id);
                let seq = match kind {
                    Kind::Thread if message.mentions_me => -1,
                    Kind::Thread => 0,
                    _ => message.seq,
                };
                Some(Saying {
                    who: Some(message.author.clone()),
                    seq,
                    what: What::Message(Box::new(message)),
                    ..self.say(id, kind, reason, place, What::Missed)
                })
            }
            NoticeKind::Ring => {
                let call = read::<Call>(text)?;
                let rings = call.status != CallStatus::Ended && call.ringing.contains(&self.me);
                let place = Place::Call {
                    call: call.id.clone(),
                    channel: call.channel.clone(),
                };
                let id = format!("ring:{}", call.id);
                let what = What::Ring(call.kind);
                // It rings only for what is left of its time.
                let left = (woken.at + RING_MS - cx.server(self.number)).min(RING_MS);
                rings.then(|| Saying {
                    who: Some(call.initiator),
                    until: Some(cx.now.unix + left),
                    ..self.say(id, Kind::Ring, Reason::Call, place, what)
                })
            }
            NoticeKind::MissedCall => {
                let call = read::<Call>(text)?;
                let place = Place::Call {
                    call: call.id.clone(),
                    channel: call.channel.clone(),
                };
                let id = format!("missed:{subject}");
                Some(Saying {
                    who: Some(call.initiator),
                    ..self.say(id, Kind::MissedCall, reason, place, What::Missed)
                })
            }
            NoticeKind::Meeting => {
                let meeting = Box::new(read::<Meeting>(text)?);
                let decided = |key: &str| {
                    let id = format!("meeting:{subject}:{key}");
                    let book = self.book.as_ref();
                    book.is_some_and(|book| book.is_decided(&id, woken.at))
                };
                let starts = meeting.starts_at.to_string();
                let (key, what) = match meeting.status {
                    MeetingStatus::Open if !decided("open") => {
                        ("open".to_owned(), What::Opened(meeting))
                    }
                    MeetingStatus::Scheduled if !decided(&starts) => {
                        (starts, What::Planned(meeting))
                    }
                    MeetingStatus::Cancelled => ("cancelled".to_owned(), What::Cancelled(meeting)),
                    MeetingStatus::Ended => return None,
                    // Such as someone at the door. The push doesn't say it.
                    _ => (woken.at.to_string(), What::Meeting(meeting)),
                };
                let place = Place::Meeting {
                    meeting: subject.clone(),
                };
                let id = format!("meeting:{subject}:{key}");
                Some(self.say(id, Kind::Meeting, reason, place, what))
            }
            NoticeKind::Card => {
                let card = read::<Card>(text)?;
                let place = Place::Card {
                    board: Some(card.board),
                    card: subject.clone(),
                };
                let what = What::SomeCard(card.summary.title);
                Some(self.say(format!("card:{subject}"), Kind::Card, reason, place, what))
            }
            NoticeKind::Review => {
                let one = read::<Option<Queued>>(text)??;
                let place = Place::Review {
                    repository: one.item.repository.clone(),
                    number: one.item.number,
                };
                let id = review(&one.item);
                let what = What::Review(Box::new(one));
                Some(self.say(id, Kind::Review, reason, place, what))
            }
            NoticeKind::Connection => {
                let all = read::<Vec<Connection>>(text)?;
                let one = all.iter().find(|one| one.id.as_ref() == Some(subject))?;
                let what = What::Lost(one.service);
                let place = Place::Connections;
                Some(self.say(lost(one)?, Kind::Connection, reason, place, what))
            }
            NoticeKind::File => None,
        }
    }
}
