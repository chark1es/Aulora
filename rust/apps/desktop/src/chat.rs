//! One conversation in a tab: its messages, what is on its way, and a field to write in.
//! `aulora-conversation` decides what is there and what was read. All tabs on it share that,
//! and each has its own place in the list.
use crate::{
    body::{self, Shown},
    people::{Heard, People},
};
use aulora_api::{Id, access::Channel, chat::Message};
use aulora_client_chat::{Names, Unsent, rights::Rights, text::Unsendable, typing};
use aulora_conversation::{Change, Conversation, Key, Place, Row, Say, Slot};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
    rows::{ListState, RowKey, list},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, ListOffset,
    Modifiers, SharedString, Subscription, Window, div, prelude::*, px,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::{
    cell::Cell,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Ask for more once this few rows are left above or below.
const NEAR: usize = 15;

/// How long to wait before asking for the same page again, if the last time brought none.
const AGAIN: Duration = Duration::from_secs(3);

/// Tells the views of one conversation apart.
static VIEWS: AtomicU32 = AtomicU32::new(0);

pub struct ChatView {
    people: Entity<People>,
    host: Host,
    pub number: u64,
    pub channel: Id,
    view: u32,
    list: ListState,
    /// One for each row, in the order of the list.
    rows: Vec<FocusHandle>,
    composer: Field,
    /// What the composer and the shared draft both had last.
    known: SharedString,
    /// Why something didn't work.
    problem: Option<SharedString>,
    /// A new message, for screen readers.
    spoken: SharedString,
    /// The message to give the keyboard to.
    target: Option<Id>,
    /// The end that was last reported as read, and whether anyone looked.
    looked: Cell<Option<Option<i64>>>,
    /// How many rows there were when more was asked for last, and when that was.
    paged: Cell<Option<(usize, Instant)>>,
    zone: TimeZone,
    _follows: [Subscription; 4],
    _tabs: Option<Subscription>,
}

fn row_key(key: &Key) -> RowKey {
    RowKey {
        // Its place in the channel is no other message's.
        id: key.seq.unsigned_abs(),
        revision: key.revision as u32,
    }
}

/// How a day is called over its first message.
fn day_name(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|before| before == day) {
        "Yesterday".into()
    } else if day.year() == today.year() {
        day.strftime("%A, %-d %B").to_string()
    } else {
        day.strftime("%-d %B %Y").to_string()
    }
}

fn why(unsendable: Unsendable) -> Option<SharedString> {
    match unsendable {
        Unsendable::Empty => None,
        Unsendable::TooLong(1) => Some("This message is one character too long.".into()),
        Unsendable::TooLong(by) => {
            Some(format!("This message is {by} characters too long.").into())
        }
    }
}

impl ChatView {
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        channel: Id,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = Field::text(host.control_id("chat.composer"), "Message", 8, cx)
            .placeholder("Write a message", cx);
        people.update(cx, |people, cx| {
            people.open(number, &channel, cx);
            people.with(number, &channel, cx, |talk, now| talk.ask_readers(now));
        });
        let closing = people.clone();
        let follows = [
            cx.subscribe(&people, |this, _, heard: &Heard, cx| this.hear(heard, cx)),
            cx.observe(&people, |this, _, cx| {
                this.follow_draft(cx);
                cx.notify();
            }),
            composer.observe(cx, |this, cx| this.typed(cx)),
            cx.on_release(move |this, cx| {
                let (number, channel, view) = (this.number, this.channel.clone(), this.view);
                closing.update(cx, |people, cx| {
                    people.with(number, &channel, cx, |talk, now| talk.hide(view, now));
                    people.close(number, &channel, cx);
                });
            }),
        ];
        let tabs = host.observe(cx, |this: &mut Self, cx| {
            if !this.host.is_shown(cx) {
                this.look_away(cx);
            }
        });
        let mut this = Self {
            people,
            _tabs: tabs,
            host,
            number,
            channel,
            view: VIEWS.fetch_add(1, Relaxed),
            list: ListState::new(0, px(400.)),
            rows: vec![],
            composer,
            known: SharedString::default(),
            problem: None,
            spoken: SharedString::default(),
            target: None,
            looked: Cell::new(None),
            paged: Cell::new(None),
            zone: TimeZone::system(),
            _follows: follows,
        };
        // Another tab can have it open already.
        let there: Vec<Key> = this.talk(cx).map_or(vec![], |talk| {
            let keys = talk.messages().keys();
            keys.cloned().collect()
        });
        this.insert(0, &there, cx);
        this.follow_draft(cx);
        this
    }

    fn talk<'a>(&self, cx: &'a App) -> Option<&'a Conversation> {
        self.people
            .read(cx)
            .conversation(self.number, &self.channel)
    }

    fn name(&self, user: &Id, cx: &App) -> SharedString {
        let account = self.people.read(cx).accounts().account(self.number);
        let name = account.and_then(|account| account.lists.person(user));
        name.unwrap_or("…").to_owned().into()
    }

    fn channel_of<'a>(&self, cx: &'a App) -> Option<&'a Channel> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        account.lists.channel(&self.channel)
    }

    // What changed in the conversation.

    fn hear(&mut self, heard: &Heard, cx: &mut Context<Self>) {
        if heard.number != self.number {
            return;
        }
        match &heard.say {
            Say::Rows {
                channel,
                place: Place::Channel,
                change,
            } if *channel == self.channel => self.change(change, cx),
            Say::Show {
                channel,
                place: Place::Channel,
                message,
            } if *channel == self.channel => {
                let at = self
                    .talk(cx)
                    .and_then(|talk| talk.messages().position(message));
                if let Some(at) = at {
                    self.list.scroll_to(ListOffset {
                        item_ix: at,
                        offset_in_item: px(0.),
                    });
                    self.target = Some(message.clone());
                }
            }
            Say::End {
                channel,
                place: Place::Channel,
            } if *channel == self.channel => self.list.scroll_to_end(),
            Say::Speak(message) if message.channel == self.channel => {
                let name = self.name(&message.author, cx);
                let names = self.named_in(message, cx);
                let text = body::plain(message.body.as_deref().unwrap_or_default(), &names);
                self.spoken = format!("{name}: {text}").into();
            }
            // It says which conversation only by who is in front.
            Say::Tell(problem) if self.looked.get().is_some() => {
                self.problem = Some(problem.clone().into());
            }
            _ => return,
        }
        cx.notify();
    }

    fn change(&mut self, change: &Change, cx: &mut Context<Self>) {
        match change {
            Change::Inserted { at, rows } => self.insert(*at, rows, cx),
            Change::Changed { at, row } => {
                self.list.change(*at, row_key(row));
                self.meet(std::slice::from_ref(&row.id), cx);
            }
            Change::Removed { at, rows } => {
                let range = *at..at + rows.len();
                self.list.splice_rows(range.clone(), []);
                self.rows.drain(range);
            }
        }
    }

    fn insert(&mut self, at: usize, keys: &[Key], cx: &mut Context<Self>) {
        let new: Vec<_> = keys.iter().map(|_| cx.focus_handle()).collect();
        let rows = keys.iter().map(row_key).zip(new.iter().cloned().map(Some));
        self.list.splice_rows(at..at, rows);
        self.rows.splice(at..at, new);
        let ids: Vec<Id> = keys.iter().map(|key| key.id.clone()).collect();
        self.meet(&ids, cx);
    }

    /// Everyone in these messages needs a name.
    fn meet(&self, messages: &[Id], cx: &mut Context<Self>) {
        let Some(talk) = self.talk(cx) else { return };
        let line = talk.messages();
        let mut people = vec![];
        for id in messages {
            let Some(row) = line.position(id).and_then(|at| line.row(at)) else {
                continue;
            };
            people.push(row.message.author.clone());
            people.extend(
                row.message
                    .reply_to
                    .iter()
                    .map(|quote| quote.author.clone()),
            );
            people.extend(row.message.mentions.users.iter().cloned());
        }
        self.ask_for(people, cx);
    }

    fn ask_for(&self, people: Vec<Id>, cx: &mut Context<Self>) {
        if !people.is_empty() {
            let (model, number) = (self.people.clone(), self.number);
            // The accounts can be what is speaking right now.
            cx.defer(move |cx| model.update(cx, |model, cx| model.meet(number, people, cx)));
        }
    }

    // Writing.

    /// The draft is shared with other tabs, and comes from the store at first.
    fn follow_draft(&mut self, cx: &mut Context<Self>) {
        let draft = self.talk(cx).map(|talk| talk.draft(&Slot::Channel));
        let Some(draft) = draft.filter(|draft| **draft != *self.known) else {
            return;
        };
        let draft = SharedString::from(draft.to_owned());
        self.known = draft.clone();
        self.composer.set_value(draft, cx);
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        if text == self.known {
            return;
        }
        self.known = text.clone();
        self.problem = None;
        let channel = self.channel.clone();
        self.people.update(cx, |people, cx| {
            people.with(self.number, &channel, cx, |talk, now| {
                talk.typed(Slot::Channel, text.to_string(), now)
            });
        });
        cx.notify();
    }

    /// Whom and what someone can name here.
    fn names(&self, cx: &App) -> Names {
        let Some(account) = self.people.read(cx).accounts().account(self.number) else {
            return Names::default();
        };
        let lists = &account.lists;
        let readers = self.talk(cx).and_then(Conversation::readers);
        let people = readers.into_iter().flatten().filter_map(|user| {
            let name = lists.person(user)?;
            Some((user.clone(), name.to_owned()))
        });
        let channels = lists.groups().into_iter().flat_map(|group| group.channels);
        let all = self
            .rights(cx)
            .is_some_and(|rights| rights.mention_everyone(false));
        Names {
            people: people.collect(),
            channels: channels.map(|one| (one.id, one.title)).collect(),
            everyone: all,
            here: all,
            ..Names::default()
        }
    }

    fn rights<'a>(&self, cx: &'a App) -> Option<Rights<'a>> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        let now = aulora_account::now();
        Some(Rights {
            channel: account.lists.channel(&self.channel)?,
            user: &account.kept.user,
            timeout_until: None,
            now: account.server_time(now.ticks).unwrap_or(now.unix),
        })
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let (names, channel, number) = (self.names(cx), self.channel.clone(), self.number);
        let sent = self.people.update(cx, |people, cx| {
            people.send(number, &channel, &Slot::Channel, &names, cx)
        });
        self.problem = sent.err().and_then(why);
        self.follow_draft(cx);
        cx.notify();
    }

    fn composer_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key == "enter"
            && stroke.modifiers == Modifiers::default()
            && !event.is_held
            && self.composer.focus_handle(cx).is_focused(w)
            && !self.composer.is_composing(cx)
        {
            self.send(cx);
            cx.stop_propagation();
        }
    }

    // Reading.

    /// Up and Down go from message to message, Home and End to the first and last one.
    fn list_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let at = self.rows.iter().position(|row| row.is_focused(w));
        let (Some(at), true) = (at, modifiers == Modifiers::default()) else {
            return;
        };
        let last = self.rows.len() - 1;
        let next = match event.keystroke.key.as_str() {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        if next == last {
            self.list.scroll_to_end();
        } else {
            self.list.scroll_to_reveal_item(next);
        }
        w.focus(&self.rows[next], cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// After a layout: what someone can read now, and whether more is needed.
    fn look(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(talk) = self.talk(cx) else { return };
        let (older, newer) = (talk.messages().has_older(), talk.messages().has_newer());
        let count = self.rows.len();
        let top = self.list.logical_scroll_top().item_ix;
        let bottom = self.list.viewport_bounds().bottom() + px(1.);
        let mut end = None;
        for at in top..count {
            match self.list.bounds_for_item(at) {
                Some(row) if row.bottom() <= bottom => end = Some(at),
                _ => break,
            }
        }
        // Following the end, the top isn't an index of a row.
        let end = end.or_else(|| (top >= count).then(|| count.checked_sub(1)).flatten());
        let seq = end.and_then(|at| Some(talk.messages().row(at)?.message.seq));
        let looks = w.is_window_active() && self.host.is_shown(cx);
        let sight = looks.then_some(seq);
        let (above, below) = (
            older && top.min(count) < NEAR,
            newer && end.is_none_or(|end| end + NEAR >= count),
        );
        let tried = self.paged.get();
        let tried = tried.is_some_and(|(rows, at)| rows == count && at.elapsed() < AGAIN);
        let (above, below) = (above && !tried, below && !tried);
        if above || below {
            self.paged.set(Some((count, Instant::now())));
        }
        if self.looked.replace(sight) == sight && !above && !below {
            return;
        }
        let (number, channel, view) = (self.number, self.channel.clone(), self.view);
        self.people.update(cx, |people, cx| {
            people.with(number, &channel, cx, |talk, now| match sight {
                Some(last) => talk.look(view, Place::Channel, last, now),
                None => talk.hide(view, now),
            });
            if above {
                people.with(number, &channel, cx, |talk, now| {
                    talk.near_start(&Place::Channel, now)
                });
            }
            if below {
                people.with(number, &channel, cx, |talk, now| {
                    talk.near_end(&Place::Channel, now)
                });
            }
        });
    }

    /// The tab is behind another one now, and isn't drawn. What arrives meanwhile is new to
    /// whoever comes back.
    fn look_away(&mut self, cx: &mut Context<Self>) {
        if self.looked.take().is_none() {
            return;
        }
        let (people, number) = (self.people.clone(), self.number);
        let (channel, view) = (self.channel.clone(), self.view);
        cx.defer(move |cx| {
            people.update(cx, |people, cx| {
                people.with(number, &channel, cx, |talk, now| talk.hide(view, now));
            });
        });
    }

    fn newest(&mut self, cx: &mut Context<Self>) {
        let (number, channel) = (self.number, self.channel.clone());
        self.people.update(cx, |people, cx| {
            people.with(number, &channel, cx, |talk, now| {
                talk.newest(&Place::Channel, now)
            });
        });
    }

    // Drawing.

    /// What the names in a message stand for, from what it says itself.
    fn named_in(&self, message: &Message, cx: &App) -> Names {
        let account = self.people.read(cx).accounts().account(self.number);
        let Some(lists) = account.map(|account| &account.lists) else {
            return Names::default();
        };
        let mentions = &message.mentions;
        let people = mentions.users.iter().filter_map(|user| {
            let name = lists.person(user)?;
            Some((user.clone(), name.to_owned()))
        });
        let channels = mentions.channels.iter().filter_map(|id| {
            let name = lists.channel(id)?.name.clone()?;
            Some((id.clone(), name))
        });
        Names {
            people: people.collect(),
            channels: channels.collect(),
            everyone: mentions.everyone,
            here: mentions.here,
            ..Names::default()
        }
    }

    fn local(&self, at: i64) -> (Date, SharedString) {
        let time = Timestamp::from_millisecond(at).unwrap_or_default();
        let time = time.to_zoned(self.zone.clone());
        (time.date(), time.strftime("%H:%M").to_string().into())
    }

    fn row(&self, at: usize, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let Some(line) = self.talk(cx).map(Conversation::messages) else {
            return div().into_any_element();
        };
        let (Some(row), Some(focus)) = (line.row(at), self.rows.get(at)) else {
            return div().into_any_element();
        };
        let Row {
            message,
            joined,
            fresh,
            ..
        } = row;
        let (day, time) = self.local(message.at);
        let before = at.checked_sub(1).and_then(|before| line.row(before));
        let new_day = before.is_none_or(|before| self.local(before.message.at).0 != day);
        let today = self.local(aulora_account::now().unix).0;
        let name = self.name(&message.author, cx);
        let (text, plain) = self.body_of(message, &name, cx);
        let joined = joined && !new_day && !fresh && message.system.is_none();
        let quote = message.reply_to.as_ref().map(|quote| {
            let author = self.name(&quote.author, cx);
            let words = quote
                .excerpt
                .as_deref()
                .unwrap_or("This message was deleted.");
            SharedString::from(format!("{author}: {words}"))
        });
        let mut spoken = format!("{name}, {time}. {plain}");
        if let Some(quote) = &quote {
            spoken += &format!(". In reply to {quote}");
        }
        let extras = self.extras(message);
        if let Some(extras) = &extras {
            spoken += &format!(". {extras}");
        }
        let id = self.host.control_id(&format!("chat.row.{}", message.id));
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .when(!joined, |x| {
                x.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .text_size(kit::small())
                                .text_color(kit::color(colors.text_muted))
                                .child(time),
                        ),
                )
            })
            .children(quote.map(|quote| {
                div()
                    .border_l_2()
                    .border_color(kit::color(colors.control))
                    .pl_2()
                    .truncate()
                    .text_size(kit::small())
                    .text_color(kit::color(colors.text_muted))
                    .child(quote)
            }))
            .child(text)
            .children(extras.map(|extras| kit::muted(colors, extras)));
        let side = if joined {
            div().flex_none().w(kit::space(9))
        } else {
            kit::face(colors, &name, 9)
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .when(new_day, |x| {
                x.child(rule(colors, day_name(day, today), false))
            })
            .when(fresh, |x| {
                x.child(rule(colors, "New messages".into(), true))
            })
            .child(
                kit::item(colors, id, spoken, focus)
                    .flex()
                    .items_start()
                    .gap_3()
                    .w_full()
                    .px_6()
                    .py_1()
                    .when(!joined, |x| x.mt_2())
                    .when(message.mentions_me, |x| {
                        x.bg(kit::color(colors.accent_soft))
                    })
                    .when(focus.is_focused(w), |x| x.bg(kit::color(colors.surface_1)))
                    .child(side)
                    .child(content),
            )
            .into_any_element()
    }

    /// What a message says, drawn and in plain words.
    fn body_of(&self, message: &Message, name: &str, cx: &App) -> (AnyElement, String) {
        let colors = self.host.colors(cx);
        let muted = |words: &str| {
            let drawn = div().text_color(kit::color(colors.text_muted));
            (
                drawn.child(words.to_owned()).into_any_element(),
                words.to_owned(),
            )
        };
        if message.deleted_at.is_some() {
            return muted("This message was deleted.");
        }
        if let Some(system) = &message.system {
            return match system.kind.as_str() {
                "pin" => muted(&format!("{name} pinned a message.")),
                // Another feature's, which this version doesn't know.
                _ => muted("Something happened here that this version can’t show."),
            };
        }
        let Some(body) = &message.body else {
            return muted("The server can’t open this message any more.");
        };
        let Shown { drawn, plain } = body::show(
            self.host.control_id(&format!("chat.body.{}", message.id)),
            body,
            &self.named_in(message, cx),
            colors,
            &self.host,
        );
        let edited = message.edited_at.is_some();
        let drawn = div()
            .child(drawn)
            .when(edited, |x| x.child(kit::muted(colors, "edited")));
        let plain = if edited {
            format!("{plain}, edited")
        } else {
            plain
        };
        (drawn.into_any_element(), plain)
    }

    /// Reactions, replies and files, in words, until each has its own control.
    fn extras(&self, message: &Message) -> Option<String> {
        if message.deleted_at.is_some() {
            return None;
        }
        let mut parts = vec![];
        let reactions = message.reactions.iter();
        parts.extend(reactions.map(|one| format!("{} {}", one.emoji, one.count)));
        if let Some(replies) = &message.replies {
            let word = if replies.count == 1 {
                "reply"
            } else {
                "replies"
            };
            parts.push(format!("{} {word}", replies.count));
        }
        match message.attachments.len() {
            0 => {}
            1 => parts.push("1 file".into()),
            files => parts.push(format!("{files} files")),
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// What the server hasn't confirmed, below the messages.
    fn waiting(&self, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let Some(talk) = self.talk(cx) else {
            return vec![];
        };
        let one = |unsent: &Unsent| {
            let id = |name: &str| self.host.control_id(&format!("chat.{name}.{}", unsent.id));
            let status = match &unsent.failed {
                Some(why) => why.clone(),
                None => "Sending…".to_owned(),
            };
            let (again, away) = (unsent.id.clone(), unsent.id.clone());
            div()
                .flex()
                .flex_col()
                .w_full()
                .px_6()
                .py_1()
                .child(kit::text(unsent.message.body.clone()))
                .child(kit::status(
                    colors,
                    id("unsent"),
                    status,
                    unsent.failed.is_some(),
                ))
                .when(unsent.failed.is_some(), |x| {
                    x.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                kit::button(colors, id("retry"), "Try again", Kind::Other, true)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let (number, id) = (this.number, again.clone());
                                        this.people.update(cx, |people, cx| {
                                            people.retry(number, id, cx);
                                        });
                                    })),
                            )
                            .child(
                                kit::button(colors, id("discard"), "Discard", Kind::Other, true)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let (number, id) = (this.number, away.clone());
                                        this.people.update(cx, |people, cx| {
                                            people.discard(number, id, cx);
                                        });
                                    })),
                            ),
                    )
                })
        };
        talk.unsent(&Place::Channel).map(one).collect()
    }

    fn typists(&self, cx: &App) -> Option<String> {
        let talk = self.talk(cx)?;
        let now = aulora_account::now();
        let account = self.people.read(cx).accounts().account(self.number)?;
        let clock = aulora_conversation::Now {
            ticks: now.ticks,
            server: account.server_time(now.ticks).unwrap_or(now.unix),
        };
        let names = talk.typing(&Place::Channel, clock);
        let names: Vec<_> = names
            .iter()
            .map(|user| self.name(user, cx).into())
            .collect();
        typing::line(&names)
    }
}

/// A line across the list with words in it.
fn rule(colors: &'static aulora_tokens::Palette, words: String, new: bool) -> Div {
    let color = kit::color(if new { colors.accent } else { colors.border });
    let line = || div().flex_1().h(px(1.)).bg(color);
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_6()
        .py_2()
        .child(line())
        .child(
            div()
                .text_size(kit::small())
                .text_color(kit::color(if new {
                    colors.accent_text
                } else {
                    colors.text_muted
                }))
                .child(words),
        )
        .child(line())
}

impl Focusable for ChatView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }
}

impl Render for ChatView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        cx.on_next_frame(w, |this, w, cx| this.look(w, cx));
        if let Some(target) = self.target.take() {
            let at = self
                .talk(cx)
                .and_then(|talk| talk.messages().position(&target));
            if let Some(row) = at.and_then(|at| self.rows.get(at)) {
                w.focus(row, cx);
            }
        }
        let id = |name: &str| self.host.control_id(&format!("chat.{name}"));
        let name: SharedString = match self.channel_of(cx) {
            Some(channel) => {
                let account = self.people.read(cx).accounts().account(self.number);
                let title = account.map(|account| account.lists.title(channel));
                title.unwrap_or_default().into()
            }
            None => SharedString::default(),
        };
        let talk = self.talk(cx);
        let loaded = talk.is_some_and(|talk| talk.messages().is_loaded());
        let empty = loaded && self.rows.is_empty();
        let more = talk.is_some_and(|talk| talk.messages().has_newer());
        let away = more || self.list.is_scrolled_to_end() == Some(false);
        let delayed = talk.is_some_and(Conversation::is_delayed);
        let refused = self.rights(cx).and_then(|rights| rights.send().err());
        let offline = self.people.read(cx).accounts().account(self.number);
        let offline = offline.is_some_and(|account| !account.is_online());
        let note = if offline {
            Some("Offline. Newer messages may be missing.")
        } else if delayed {
            Some("The server is slow to answer. Newer messages may be missing.")
        } else {
            None
        };
        let view = cx.entity().downgrade();
        let rows = list(self.list.clone(), move |at, w, cx| {
            let row = view.update(cx, |this, cx| this.row(at, w, cx));
            row.unwrap_or_else(|_| div().into_any_element())
        });
        let messages = div()
            .id("messages")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_key_down(cx.listener(Self::list_key))
            .child(rows.size_full())
            .when(!loaded, |x| {
                let words = kit::status(colors, id("loading"), "Loading…", false);
                x.child(words.absolute().top_0().p_6())
            })
            .when(empty, |x| {
                x.child(
                    kit::text("Nobody has written here yet.")
                        .absolute()
                        .top_0()
                        .p_6(),
                )
            })
            .when(away && loaded && !empty, |x| {
                x.child(
                    div().absolute().bottom_2().right_6().child(
                        kit::button(colors, id("newest"), "Newest messages", Kind::Other, true)
                            .on_click(cx.listener(|this, _, _, cx| this.newest(cx))),
                    ),
                )
            });
        let writing = match refused {
            Some(refusal) => kit::text(refusal.message())
                .px_6()
                .py_3()
                .into_any_element(),
            None => div()
                .id("writing")
                .w_full()
                .px_6()
                .pb_4()
                .on_key_down(cx.listener(Self::composer_key))
                .child(self.composer.show_bare(colors, w, cx))
                .into_any_element(),
        };
        div()
            .id("chat")
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .child(
                div()
                    .flex_none()
                    .px_6()
                    .py_3()
                    .border_b_1()
                    .border_color(kit::color(colors.border))
                    .child(kit::title(id("title"), name)),
            )
            .children(note.map(|note| {
                div()
                    .px_6()
                    .py_1()
                    .child(kit::status(colors, id("note"), note, false))
            }))
            .child(messages)
            .children(self.waiting(cx))
            .children(self.problem.clone().map(|problem| {
                div()
                    .px_6()
                    .py_1()
                    .child(kit::status(colors, id("problem"), problem, true))
            }))
            .child(
                div()
                    .h(kit::space(5))
                    .flex_none()
                    .px_6()
                    .children(self.typists(cx).map(|line| kit::muted(colors, line))),
            )
            .child(writing)
            .child(kit::spoken(id("spoken"), self.spoken.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_day_has_the_shortest_name_that_is_clear() {
        let today = date(2026, 12, 28);
        for (day, name) in [
            (today, "Today"),
            (date(2026, 12, 27), "Yesterday"),
            (date(2026, 12, 24), "Thursday, 24 December"),
            (date(2025, 12, 28), "28 December 2025"),
        ] {
            assert_eq!(day_name(day, today), name);
        }
        let new_year = date(2027, 1, 1);
        assert_eq!(day_name(date(2026, 12, 31), new_year), "Yesterday");
    }

    #[test]
    fn a_message_that_is_too_long_says_by_how_much() {
        assert_eq!(why(Unsendable::Empty), None);
        assert!(why(Unsendable::TooLong(1)).unwrap().contains("one"));
        assert!(why(Unsendable::TooLong(12)).unwrap().contains("12"));
    }
}
