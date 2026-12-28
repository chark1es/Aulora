//! One conversation in a tab: its name, its messages, and beside them a thread or what is
//! pinned. `aulora-conversation` decides what is there and what was read.
mod emoji;
mod find;
mod lane;
mod paper;
#[cfg(test)]
pub(crate) mod tests;
mod viewer;

pub use self::find::FindView;
use crate::{
    acting::{self, Acting, Acts},
    body, calls,
    people::{Heard, People},
    workspace::place_of,
};
use aulora_api::{Id, access::ChannelKind, chat::Message};
use aulora_conversation::{Conversation, Now, Out, Place, Say, Thread};
use aulora_people::{Offer, offers};
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, AnyView, App, AppContext, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, SharedString, Subscription, Window, div, prelude::*,
};
use lane::{Lane, OpenPdf, OpenPicture, OpenThread};
use paper::Paper;
use viewer::{Closed, Viewer};

/// The names of what is at the side, for [`ChatView::part`].
const THREAD: &str = "thread.";
const PINS: &str = "pins";
const MEMBERS: &str = "members";

/// What is beside the messages.
enum Side {
    Thread(Id, Entity<Lane>),
    Pins(FocusHandle),
    Members(AnyView, FocusHandle),
}

/// What can take the place of everything else.
enum Shown {
    Picture(Entity<Viewer>),
    Pdf(Entity<Paper>),
}

impl Shown {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Picture(viewer) => viewer.focus_handle(cx),
            Self::Pdf(paper) => paper.focus_handle(cx),
        }
    }

    fn drawn(&self) -> AnyElement {
        match self {
            Self::Picture(viewer) => viewer.clone().into_any_element(),
            Self::Pdf(paper) => paper.clone().into_any_element(),
        }
    }
}

/// A picture or a PDF in place of everything else, and where it came from.
struct Viewing {
    shown: Shown,
    from: Entity<Lane>,
    message: Id,
    _closed: Subscription,
}

pub struct ChatView {
    people: Entity<People>,
    host: Host,
    pub number: u64,
    pub channel: Id,
    main: Entity<Lane>,
    side: Option<Side>,
    viewing: Option<Viewing>,
    /// The next frame gives the keyboard to the side, or to the picture.
    enters: bool,
    /// What someone can do with the conversation is shown under its name.
    options: bool,
    acting: Acting,
    /// The message that this tab goes to, which can be in a thread.
    wanted: Option<Id>,
    _follows: [Subscription; 6],
}

impl ChatView {
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        channel: Id,
        cx: &mut Context<Self>,
    ) -> Self {
        people.update(cx, |people, cx| people.open(number, &channel, cx));
        let main = {
            let (people, host, channel) = (people.clone(), host.clone(), channel.clone());
            cx.new(|cx| Lane::new(people, host, number, channel, Place::Channel, cx))
        };
        let closing = people.clone();
        let follows = [
            cx.observe(&people, |_, _, cx| cx.notify()),
            cx.subscribe(&people, |this, _, heard: &Heard, cx| this.hear(heard, cx)),
            cx.subscribe(&main, |this, _, open: &OpenThread, cx| {
                this.open_thread(open.0.clone(), cx);
            }),
            cx.subscribe(&main, |this, lane, open: &OpenPicture, cx| {
                this.open_picture(lane, open, cx);
            }),
            cx.subscribe(&main, |this, lane, open: &OpenPdf, cx| {
                this.open_pdf(lane, open, cx);
            }),
            cx.on_release(move |this, cx| {
                closing.update(cx, |people, cx| {
                    people.close(this.number, &this.channel, cx);
                });
            }),
        ];
        Self {
            people,
            host,
            number,
            channel,
            main,
            side: None,
            viewing: None,
            enters: false,
            options: false,
            acting: Acting::default(),
            wanted: None,
            _follows: follows,
        }
    }

    fn talk<'a>(&self, cx: &'a App) -> Option<&'a Conversation> {
        let people = self.people.read(cx);
        people.conversation(self.number, &self.channel)
    }

    fn with(&mut self, cx: &mut Context<Self>, call: impl FnOnce(&mut Conversation, Now) -> Out) {
        let (number, channel) = (self.number, self.channel.clone());
        self.people
            .update(cx, |people, cx| people.with(number, &channel, cx, call));
    }

    fn hear(&mut self, heard: &Heard, cx: &mut Context<Self>) {
        if heard.number != self.number {
            return;
        }
        match &heard.say {
            // What is pinned can be a reply. The other tabs stay where they are.
            Say::Show {
                channel,
                place: Place::Thread(root),
                message,
            } if *channel == self.channel && self.wanted.as_ref() == Some(message) => {
                self.open_thread(root.clone(), cx);
                self.wanted = None;
                if let Some(Side::Thread(_, lane)) = &self.side {
                    lane.update(cx, |lane, cx| lane.show(message, cx));
                }
            }
            // For a reply, the first message of its thread comes before it.
            Say::Show {
                channel, message, ..
            } if *channel == self.channel && self.wanted.as_ref() == Some(message) => {
                self.wanted = None;
            }
            _ => return,
        }
        cx.notify();
    }

    /// The thread that is open beside the messages. Nothing at all while a picture is in the
    /// place of both.
    pub fn within(&self) -> Option<Vec<String>> {
        if self.viewing.is_some() {
            return None;
        }
        Some(match &self.side {
            Some(Side::Thread(root, _)) => vec![root.to_string()],
            Some(Side::Pins(_) | Side::Members(..)) | None => vec![],
        })
    }

    /// What is open at the side, with a star if it has the keyboard.
    pub fn part(&self, focus: Option<&FocusHandle>, cx: &App) -> Option<String> {
        let (name, own) = match self.side.as_ref()? {
            Side::Thread(root, lane) => (format!("{THREAD}{root}"), lane.focus_handle(cx)),
            Side::Pins(focus) => (PINS.to_owned(), focus.clone()),
            Side::Members(_, focus) => (MEMBERS.to_owned(), focus.clone()),
        };
        let star = if focus == Some(&own) { "*" } else { "" };
        Some(name + star)
    }

    pub fn come_back(&mut self, part: &str, cx: &mut Context<Self>) {
        let name = part.trim_end_matches('*');
        match name {
            PINS => self.open_pins(cx),
            MEMBERS => self.open_members(cx),
            _ => match name.strip_prefix(THREAD).and_then(Id::new) {
                Some(root) => self.open_thread(root, cx),
                None => return,
            },
        }
        self.enters = name != part;
    }

    fn open_thread(&mut self, root: Id, cx: &mut Context<Self>) {
        self.enters = true;
        let open = matches!(&self.side, Some(Side::Thread(shown, _)) if *shown == root);
        if !open {
            let (people, host) = (self.people.clone(), self.host.clone());
            let (number, channel) = (self.number, self.channel.clone());
            let place = Place::Thread(root.clone());
            let lane = cx.new(|cx| Lane::new(people, host, number, channel, place, cx));
            // It ends with the thread.
            cx.subscribe(&lane, |this, lane, open: &OpenPicture, cx| {
                this.open_picture(lane, open, cx);
            })
            .detach();
            cx.subscribe(&lane, |this, lane, open: &OpenPdf, cx| {
                this.open_pdf(lane, open, cx);
            })
            .detach();
            self.side = Some(Side::Thread(root, lane));
        }
        cx.notify();
    }

    fn open_picture(&mut self, from: Entity<Lane>, open: &OpenPicture, cx: &mut Context<Self>) {
        let (people, host, number) = (self.people.clone(), self.host.clone(), self.number);
        let (files, at) = (open.files.clone(), open.at);
        let viewer = cx.new(|cx| Viewer::new(people, host, number, files, at, cx));
        let closed = cx.subscribe(&viewer, |this, _, _: &Closed, cx| this.close_shown(cx));
        self.show_alone(
            Shown::Picture(viewer),
            closed,
            from,
            open.message.clone(),
            cx,
        );
    }

    fn open_pdf(&mut self, from: Entity<Lane>, open: &OpenPdf, cx: &mut Context<Self>) {
        let (people, host, number) = (self.people.clone(), self.host.clone(), self.number);
        let (file, name) = (open.file.clone(), open.name.clone());
        let paper = cx.new(|cx| Paper::new(people, host, number, file, name, cx));
        let closed = cx.subscribe(&paper, |this, _, _: &Closed, cx| this.close_shown(cx));
        self.show_alone(Shown::Pdf(paper), closed, from, open.message.clone(), cx);
    }

    fn show_alone(
        &mut self,
        shown: Shown,
        closed: Subscription,
        from: Entity<Lane>,
        message: Id,
        cx: &mut Context<Self>,
    ) {
        // Nobody sees the messages meanwhile, so nothing of them counts as read.
        self.main.update(cx, |lane, cx| lane.look_away(cx));
        if let Some(Side::Thread(_, lane)) = &self.side {
            lane.update(cx, |lane, cx| lane.look_away(cx));
        }
        self.viewing = Some(Viewing {
            shown,
            from,
            message,
            _closed: closed,
        });
        self.enters = true;
        cx.notify();
    }

    /// Back to the message that the file is in.
    fn close_shown(&mut self, cx: &mut Context<Self>) {
        if let Some(Viewing { from, message, .. }) = self.viewing.take() {
            from.update(cx, |lane, cx| lane.come_back(message, cx));
            cx.notify();
        }
    }

    fn open_pins(&mut self, cx: &mut Context<Self>) {
        self.side = Some(Side::Pins(cx.focus_handle()));
        self.enters = true;
        self.with(cx, |talk, now| talk.pins(false, now));
        cx.notify();
    }

    /// Who is here. In a channel for everybody, that is the whole workspace.
    fn open_members(&mut self, cx: &mut Context<Self>) {
        let account = self.people.read(cx).accounts().account(self.number);
        let channel = account.and_then(|account| account.lists.channel(&self.channel));
        let Some(channel) = channel else { return };
        let some = channel.private || channel.kind.is_direct();
        let within = some.then(|| self.channel.clone());
        let (members, focus) = aulora_desktop_people::beside(&self.host, within, cx);
        self.side = Some(Side::Members(members, focus));
        self.enters = true;
        cx.notify();
    }

    fn close_side(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.side = None;
        w.focus(&self.main.focus_handle(cx), cx);
        cx.notify();
    }

    /// Shows a message, also one in a thread or from long ago.
    pub fn go_to(&mut self, message: Id, cx: &mut Context<Self>) {
        self.viewing = None;
        self.wanted = Some(message.clone());
        self.main.update(cx, |lane, cx| lane.go_to(message, cx));
    }

    /// Mod+F, for a PDF that is open.
    pub fn find(&self, w: &mut Window, cx: &mut App) -> bool {
        match self.viewing.as_ref().map(|viewing| &viewing.shown) {
            Some(Shown::Pdf(paper)) => {
                let paper = paper.clone();
                paper.update(cx, |paper, cx| paper.find(w, cx))
            }
            Some(Shown::Picture(_)) | None => false,
        }
    }

    fn name(&self, user: &Id, cx: &App) -> SharedString {
        let account = self.people.read(cx).accounts().account(self.number);
        let name = account.map_or("…", |account| account.lists.called(user));
        name.to_owned().into()
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("chat.{name}"))
    }

    /// The first message of a thread, over its replies.
    fn root(&self, thread: &Thread, cx: &App) -> Option<Div> {
        let colors = self.host.colors(cx);
        let message = thread.root.as_ref()?;
        let shown = self.quoted(message, cx);
        let name = self.name(&message.author, cx);
        Some(
            div()
                .flex_none()
                .px_6()
                .py_3()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .child(kit::note(colors, self.id("root.name"), name))
                .child(
                    div()
                        .id(self.id("root"))
                        .max_h(kit::space(40))
                        .overflow_y_scroll()
                        .child(kit::paragraph(self.id("root.text"), shown)),
                ),
        )
    }

    /// The words of a message outside of a list.
    fn quoted(&self, message: &Message, cx: &App) -> String {
        let account = self.people.read(cx).accounts().account(self.number);
        body::words(message, account.map(|account| &account.lists))
    }

    fn side(&self, side: &Side, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let close = kit::button(colors, self.id("side.close"), "Close", Kind::Quiet, true)
            .on_click(cx.listener(|this, _, w, cx| this.close_side(w, cx)));
        let head = |title: &'static str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_6()
                .py_3()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .child(
                    div()
                        .flex_1()
                        .child(kit::section(self.id("side.title"), title)),
                )
        };
        let panel = div()
            .id(self.id("side"))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(kit::color(colors.border))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.close_side(w, cx);
                    cx.stop_propagation();
                }
            }));
        match side {
            Side::Thread(root, lane) => {
                let thread = self.talk(cx).and_then(|talk| talk.thread(root));
                let follow = thread.map(|thread| {
                    let words = if thread.following {
                        "Unfollow"
                    } else {
                        "Follow"
                    };
                    let (root, follows) = (root.clone(), thread.following);
                    kit::button(colors, self.id("side.follow"), words, Kind::Quiet, true)
                        .aria_label(format!("{words} this thread"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let root = root.clone();
                            this.with(cx, |talk, now| talk.follow_thread(root, !follows, now));
                        }))
                });
                let problem = thread.and_then(|thread| thread.problem.clone());
                panel
                    .child(head("Thread").children(follow).child(close))
                    .children(thread.and_then(|thread| self.root(thread, cx)))
                    .children(
                        problem
                            .map(|words| kit::status(colors, self.id("side.problem"), words, true)),
                    )
                    .child(lane.clone())
                    .into_any_element()
            }
            Side::Pins(focus) => panel
                .track_focus(focus)
                .child(head("Pinned messages").child(close))
                .child(self.pins(cx))
                .into_any_element(),
            Side::Members(members, _) => panel
                .child(head("Members").child(close))
                .child(div().flex_1().min_h_0().w_full().child(members.clone()))
                .into_any_element(),
        }
    }

    fn pins(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let Some(pinned) = self.talk(cx).map(Conversation::pinned) else {
            return div().into_any_element();
        };
        let rows = pinned.messages.iter().map(|message| {
            let name = self.name(&message.author, cx);
            let words = self.quoted(message, cx);
            let own = message.id.clone();
            let id = self.id(&format!("pin.{}", message.id));
            let go = kit::button(colors, id, "Go to message", Kind::Quiet, true)
                .aria_label(format!("Go to the message of {name}: {words}"))
                .on_click(cx.listener(move |this, _, _, cx| this.go_to(own.clone(), cx)));
            div()
                .flex()
                .flex_col()
                .items_start()
                .w_full()
                .px_6()
                .py_2()
                .child(kit::muted(colors, name))
                .child(kit::text(words))
                .child(go)
        });
        let rows: Vec<_> = rows.collect();
        let nothing = rows.is_empty().then(|| {
            let words = if pinned.is_loaded {
                "Nothing is pinned here."
            } else {
                "Loading…"
            };
            div()
                .p_6()
                .child(kit::status(colors, self.id("pins.status"), words, false))
        });
        let more = pinned.next.is_some().then(|| {
            kit::button(colors, self.id("pins.more"), "Show more", Kind::Other, true).on_click(
                cx.listener(|this, _, _, cx| this.with(cx, |talk, now| talk.pins(true, now))),
            )
        });
        div()
            .id(self.id("pins"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(nothing)
            .children(rows)
            .children(more)
            .into_any_element()
    }

    fn head(&self, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let account = self.people.read(cx).accounts().account(self.number);
        let lists = account.map(|account| &account.lists);
        let channel = lists.and_then(|lists| lists.channel(&self.channel));
        let title = lists.zip(channel).map(|(lists, it)| lists.title(it));
        let topic = channel.and_then(|channel| channel.topic.clone());
        let topic = topic.filter(|topic| !topic.trim().is_empty());
        let topic = topic.or_else(|| self.main.read(cx).presence(cx));
        let can_call = channel
            .filter(|channel| channel.kind.is_direct() || channel.kind == ChannelKind::Voice);
        let call = can_call.and_then(|channel| calls::route_to(&channel.id));
        let call = call.map(|route| {
            let host = self.host.clone();
            kit::button(colors, self.id("call"), "Call", Kind::Other, true).on_click(
                move |event: &ClickEvent, w, cx| {
                    let place = place_of(event, cx);
                    host.open(&route, place, w, cx);
                },
            )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(kit::title(self.id("title"), title.unwrap_or_default()))
                    .children(
                        topic.map(|topic| kit::note(colors, self.id("topic"), topic).truncate()),
                    ),
            )
            .children(call)
            .child(
                kit::button(colors, self.id("members"), "Members", Kind::Other, true)
                    .aria_label("Members of this conversation")
                    .on_click(cx.listener(|this, _, _, cx| this.open_members(cx))),
            )
            .child(
                kit::button(colors, self.id("pinned"), "Pinned", Kind::Other, true)
                    .aria_label("Pinned messages")
                    .on_click(cx.listener(|this, _, _, cx| this.open_pins(cx))),
            )
            .child(
                kit::button(colors, self.id("options"), "Options", Kind::Other, true)
                    .aria_label("Options of this conversation")
                    .aria_expanded(self.options)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.options = !this.options;
                        this.acting.refused = None;
                        cx.notify();
                    })),
            )
    }

    /// What someone can do with the conversation for themselves.
    fn offered(&self, cx: &Context<Self>) -> Option<Div> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        let kind = account.lists.channel(&self.channel)?.kind;
        let now = aulora_account::now();
        let now = account.server_time(now.ticks).unwrap_or(now.unix);
        let colors = self.host.colors(cx);
        let buttons = offers(account, &self.channel, now).into_iter().enumerate();
        let buttons = buttons.map(|(at, offer)| {
            let id = self.id(&format!("option.{at}"));
            kit::button(colors, id, offer.label(kind), Kind::Other, true)
                .on_click(cx.listener(move |this, _, w, cx| this.choose(offer, w, cx)))
        });
        let buttons: Vec<_> = buttons.collect();
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .gap_2()
                .px_6()
                .py_2()
                .border_b_1()
                .border_color(kit::color(colors.border))
                .children(buttons),
        )
    }

    fn choose(&mut self, offer: Offer, w: &mut Window, cx: &mut Context<Self>) {
        self.options = false;
        // The button goes, and the keyboard with it.
        w.focus(&self.main.focus_handle(cx), cx);
        cx.notify();
        let (host, channel) = (self.host.clone(), self.channel.clone());
        acting::choose(self, &host, &channel, offer, w, cx);
    }

    /// Whether newer messages can be missing, in words.
    fn note(&self, cx: &App) -> Option<&'static str> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        if !account.is_online() {
            return Some("Offline. Newer messages may be missing.");
        }
        let delayed = self.talk(cx).is_some_and(Conversation::is_delayed);
        delayed.then_some("The server is slow to answer. Newer messages may be missing.")
    }
}

impl Acts for ChatView {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

impl Focusable for ChatView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.viewing {
            Some(viewing) => viewing.shown.focus_handle(cx),
            None => self.main.focus_handle(cx),
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        if std::mem::take(&mut self.enters) {
            match (&self.viewing, &self.side) {
                (Some(viewing), _) => w.focus(&viewing.shown.focus_handle(cx), cx),
                (None, Some(Side::Thread(_, lane))) => w.focus(&lane.focus_handle(cx), cx),
                (None, Some(Side::Pins(focus) | Side::Members(_, focus))) => w.focus(focus, cx),
                (None, None) => {}
            }
        }
        if self.talk(cx).is_none_or(Conversation::is_closed) {
            // The list of channels says so too, a moment later.
            let words = "You can’t see this conversation any more.";
            return kit::page(self.id("closed"), words).child(kit::text(words));
        }
        if let Some(viewing) = &self.viewing {
            return div()
                .id(self.id("viewing"))
                .size_full()
                .child(viewing.shown.drawn());
        }
        let note = self.note(cx).map(|note| {
            div()
                .flex_none()
                .px_6()
                .py_1()
                .child(kit::status(colors, self.id("note"), note, false))
        });
        div()
            .id(self.id("chat"))
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.chat))
            .child(self.head(cx))
            .children(self.options.then(|| self.offered(cx)).flatten())
            .children(self.acting.refused.clone().map(|words| {
                let words = kit::status(colors, self.id("refused"), words, true);
                div().flex_none().px_6().py_1().child(words)
            }))
            .children(note)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.main.clone()),
                    )
                    .children(self.side.as_ref().map(|side| self.side(side, cx))),
            )
    }
}
