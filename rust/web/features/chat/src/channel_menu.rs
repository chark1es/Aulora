//! What can be done with a whole channel: in the dialog of the open one, and in
//! the menu of a right click on any of the list.
use crate::{
    dialogs::{Late, late as late_message},
    room::Room,
    row::card,
    search::Search,
    shelf,
};
use aulora_api::{
    Id,
    access::{Cursor, HideChannel, JoinChannel, LeaveChannel, Permission, PinDirect, channel_link},
    chat::{MarkRead, Message, Pins},
    read,
};
use aulora_client_chat::Pinned;
use aulora_web_client::{StreamUpdate, Subscription};
use aulora_web_identity::run;
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, For, Icon, IconButton, Menu, MenuItem, Show, icon, icons};
use aulora_web_workspace::{LateDialog, chat_stream, copy, late, workspace};
use leptos::{ev::MouseEvent, prelude::*, task::spawn_local};
use web_sys::HtmlElement;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Search,
    Pins,
    People,
    MarkRead,
    CopyLink,
    Notices,
    Pin,
    Unpin,
    Show,
    Hide,
    Join,
    Leave,
    Up,
    Down,
    Settings,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Search => "Search in this channel",
            Self::Pins => "Pinned messages",
            Self::People => "People",
            Self::MarkRead => "Mark as read",
            Self::CopyLink => "Copy link",
            Self::Notices => "Notifications",
            Self::Pin => "Pin to the list",
            Self::Unpin => "Unpin from the list",
            Self::Show => "Show in the list",
            Self::Hide => "Hide from the list",
            Self::Join => "Join",
            Self::Leave => "Leave",
            Self::Up => "Move up",
            Self::Down => "Move down",
            Self::Settings => "Channel settings",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Search => icons::SEARCH,
            Self::Pins | Self::Pin | Self::Unpin => icons::PIN,
            Self::People => icons::PEOPLE,
            Self::MarkRead => icons::CHECK,
            Self::CopyLink => icons::LINK,
            Self::Notices => icons::BELL,
            Self::Show | Self::Hide => icons::EYE,
            Self::Join => icons::PLUS,
            Self::Leave => icons::EXIT,
            Self::Up => icons::UP,
            Self::Down => icons::DOWN,
            Self::Settings => icons::SETTINGS,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ChannelMenu {
    /// The channel that it is about. In the list that is another one each time.
    about: RwSignal<Option<Id>>,
    /// The open channel, for the dialog in its header.
    room: Option<Room>,
    /// For the list: something moved, and the focus goes along.
    moved: Callback<Id>,
    choosing: RwSignal<bool>,
    searching: RwSignal<bool>,
    pins: RwSignal<bool>,
    people: RwSignal<bool>,
    notices: RwSignal<bool>,
    settings: RwSignal<bool>,
    menu: Menu,
}

impl ChannelMenu {
    fn new(about: Option<Id>, room: Option<Room>, menu: Menu, moved: Callback<Id>) -> Self {
        Self {
            about: RwSignal::new(about),
            room,
            moved,
            choosing: RwSignal::new(false),
            searching: RwSignal::new(false),
            pins: RwSignal::new(false),
            people: RwSignal::new(false),
            notices: RwSignal::new(false),
            settings: RwSignal::new(false),
            menu,
        }
    }

    pub fn of_room(room: Room) -> Self {
        let nothing = Callback::new(|_| {});
        Self::new(Some(room.id()), Some(room), Menu::default(), nothing)
    }

    /// `menu` is the one of the whole list, which draws it.
    pub fn of_list(menu: Menu, moved: Callback<Id>) -> Self {
        Self::new(None, None, menu, moved)
    }

    /// Opens the menu for one channel of the list.
    pub fn open(&self, id: Id, event: &MouseEvent, thing: &HtmlElement) {
        // The dialogs belong to one channel.
        if self
            .about
            .with_untracked(|about| about.as_ref() != Some(&id))
        {
            self.about.set(Some(id));
        }
        let own = *self;
        let offered = untrack(|| self.offered()).into_iter();
        let items = offered.map(|action| {
            MenuItem::new(action.name(), move || own.choose(action)).icon(action.icon())
        });
        let title = untrack(|| self.title());
        self.menu.open(event, thing, title, items.collect());
    }

    fn title(&self) -> String {
        let about = self.about.get();
        let channel = about.and_then(|id| workspace().channel(&id));
        channel
            .map(|channel| workspace().title(&channel))
            .unwrap_or_default()
    }

    fn offered(&self) -> Vec<Action> {
        let Some(channel) = self.about.get().and_then(|id| workspace().channel(&id)) else {
            return vec![];
        };
        let own = workspace()
            .preferences()
            .with(|preferences| preferences.get(&channel.id).cloned());
        let pinned = own.as_ref().is_some_and(|own| own.pinned_at.is_some());
        let hidden = own.is_some_and(|own| own.hidden);
        let direct = channel.kind.is_direct();
        let manages = !direct && channel.permissions.has(Permission::ManageChannels);
        // The settings have buttons for it. In the list, one sees it move.
        let moves = manages && self.room.is_none() && workspace().is_listed(&channel);
        let either = |on: bool, yes: Action, no: Action| if on { yes } else { no };
        [
            (Action::Search, true),
            (Action::Pins, true),
            (Action::People, true),
            (Action::MarkRead, true),
            (Action::CopyLink, true),
            (Action::Notices, true),
            (either(pinned, Action::Unpin, Action::Pin), direct),
            (either(hidden, Action::Show, Action::Hide), true),
            (
                either(channel.joined, Action::Leave, Action::Join),
                !direct && (channel.joined || !channel.private),
            ),
            (Action::Up, moves),
            (Action::Down, moves),
            (Action::Settings, manages),
        ]
        .into_iter()
        .filter_map(|(action, offered)| offered.then_some(action))
        .collect()
    }

    fn choose(&self, action: Action) {
        self.choosing.set(false);
        let Some(channel) = self.about.get_untracked() else {
            return;
        };
        let shell = workspace().shell();
        match action {
            Action::Search => self.searching.set(true),
            Action::Pins => self.pins.set(true),
            Action::People => self.people.set(true),
            Action::Notices => self.notices.set(true),
            Action::Settings => self.settings.set(true),
            Action::MarkRead => {
                // The server goes no further than the last message, which need not be
                // loaded here. It tells every view how far that was.
                let seq = i64::MAX;
                run(shell, MarkRead { channel, seq }, |()| {});
            }
            Action::CopyLink => {
                if let Ok(origin) = window().location().origin() {
                    copy(shell, channel_link(&origin, &channel));
                }
            }
            Action::Pin | Action::Unpin => {
                let pinned = action == Action::Pin;
                run(shell, PinDirect { channel, pinned }, |()| {});
            }
            Action::Show | Action::Hide => {
                let hidden = action == Action::Hide;
                run(shell, HideChannel { channel, hidden }, |()| {});
            }
            Action::Join => run(shell, JoinChannel { channel }, |()| {}),
            Action::Leave => run(shell, LeaveChannel { channel }, |()| {}),
            Action::Up | Action::Down => {
                let down = action == Action::Down;
                if workspace().step_channel(&channel, down).is_some() {
                    self.moved.run(channel);
                }
            }
        }
    }

    /// The buttons in the header of the open channel, and the dialog of the last one.
    /// `here` shows who is here, beside the channel.
    pub fn buttons(self, here: RwSignal<bool>) -> AnyView {
        let button = move |icon: Icon, label: &'static str, open: RwSignal<bool>| {
            let on_click = Callback::new(move |()| open.set(true));
            view! { <IconButton icon label on_click dialog=true /> }
        };
        view! {
            {button(icons::SEARCH, "Search here", self.searching)}
            <button
                class="icon-button"
                type="button"
                aria-label="Who is here"
                data-tip="Who is here"
                aria-pressed=move || here.get().to_string()
                on:click=move |_| here.update(|here| *here = !*here)
            >
                {icon(icons::PEOPLE)}
            </button>
            {button(icons::MORE, "Channel menu", self.choosing)}
            <Dialog open=self.choosing title=Signal::derive(move || self.title())>
                <div class="stack">
                    <For each=move || self.offered() key=|action| *action let(action)>
                        <button class="button" type="button" on:click=move |_| self.choose(action)>
                            {action.name()}
                        </button>
                    </For>
                </div>
            </Dialog>
        }
        .into_any()
    }

    /// What the actions open.
    pub fn dialogs(self) -> AnyView {
        let show = Callback::new(move |message: Id| {
            self.pins.set(false);
            match (self.room, self.about.get_untracked()) {
                (Some(room), _) => room.go_to(message),
                (None, Some(channel)) => {
                    let shell = workspace().shell();
                    shell.go(&Route::Message { channel, message });
                }
                (None, None) => {}
            }
        });
        let shell = workspace().shell();
        (move || {
            self.about.get().map(|id| {
                view! {
                    <Search open=self.searching channel=Some(id.clone()) />
                    {late_message(
                        shell,
                        vec![self.pins],
                        Late::Pins {
                            open: self.pins,
                            channel: id.clone(),
                            show,
                        },
                    )}
                    {late_message(
                        shell,
                        vec![self.notices],
                        Late::Notices {
                            open: self.notices,
                            channel: id.clone(),
                            title: Signal::derive(move || self.title()),
                        },
                    )}
                    {late(LateDialog::ChannelPeople {
                        open: self.people,
                        channel: id.clone(),
                    })}
                    {late(LateDialog::ChannelSettings {
                        open: self.settings,
                        channel: id,
                    })}
                }
            })
        })
        .into_any()
    }
}

/// Only for the part: see `dialogs.rs`.
#[component]
pub(crate) fn PinList(open: RwSignal<bool>, channel: Id, show: Callback<Id>) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(channel);
    let pins = RwSignal::new(Pinned::default());
    let problem = RwSignal::new(None::<String>);
    let round = StoredValue::new(0_u32);
    let load = move |before: Option<Cursor>| {
        let is_first = before.is_none();
        let channel = id.get_value();
        round.update_value(|r| *r += 1);
        let own = round.get_value();
        pins.update_untracked(Pinned::asked);
        spawn_local(async move {
            let page = shell.http().ask(&Pins { channel, before }).await;
            // Only the last question counts.
            if round.try_get_value() != Some(own) {
                return;
            }
            match page {
                Ok(page) => {
                    pins.update(|pins| pins.add(page, is_first));
                    problem.set(None);
                }
                Err(failure) => {
                    pins.update_untracked(Pinned::gave_up);
                    problem.set(Some(failure.message));
                }
            }
        });
    };
    // What becomes of the messages while someone looks at them. The channel itself need not be
    // open.
    let hear = move |update: &StreamUpdate| {
        if pins.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } if kind == "message" => {
                if let Some(message) = read::<Message>(data) {
                    pins.maybe_update(|pins| pins.receive(&message));
                }
            }
            // Events are missing.
            StreamUpdate::Snapshot { .. } => load(None),
            StreamUpdate::Closed(_) => {
                round.update_value(|r| *r += 1);
                pins.set(Pinned::default());
            }
            _ => {}
        }
    };
    let subscription = StoredValue::new_local(None::<Subscription>);
    Effect::new(move |_| {
        if !open.get() {
            subscription.set_value(None);
            return;
        }
        pins.set(Pinned::default());
        problem.set(None);
        load(None);
        let stream = id.with_value(chat_stream);
        let from = shell.local();
        let from = from.and_then(|local| shelf::cursor(&local, &stream));
        let live = shell.live();
        subscription.set_value(Some(live.subscribe_from(&stream, from, hear)));
    });
    view! {
        <Dialog open title="Pinned messages">
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <Show when=move || pins.with(|pins| pins.is_loaded && pins.messages.is_empty())>
                <p>"Nothing is pinned here."</p>
            </Show>
            <ul role="list" class="rows">
                <For
                    each=move || pins.with(|pins| pins.messages.clone())
                    key=|one: &Message| {
                        let replies = one.replies.as_ref().map(|replies| replies.count);
                        (one.id.clone(), one.edited_at, replies)
                    }
                    let(one)
                >
                    <li>{card(&one, None, show)}</li>
                </For>
            </ul>
            <Show when=move || pins.with(|pins| pins.next.is_some())>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| load(pins.with_untracked(|pins| pins.next.clone()))
                >
                    "Show more"
                </button>
            </Show>
        </Dialog>
    }
}
