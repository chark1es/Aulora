//! Who is here, beside the channel: by role, and those who are away at the end.
//!
//! Everybody sees a public channel, so the server groups and counts them, a page at
//! a time. A private channel or a conversation has few people, who are grouped here.
use crate::room::Room;
use aulora_api::{
    Id,
    access::Readers,
    people::{After, Directory, Section, SectionCount, Sections, Status},
};
use aulora_client_chat::here::{Present, groups};
use aulora_web_shell::{Route, Shell, pause};
use aulora_web_ui::{For, IconButton, Show, follow, fresh_id, icon, icons};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// One look for many who come and go at once.
const GATHER: Duration = Duration::from_secs(2);
/// Those who aren't on screen can come too.
const AGAIN: Duration = Duration::from_secs(60);

/// What the panel gets from its channel, through the context.
#[derive(Clone, Copy)]
pub struct Beside {
    pub room: Room,
    pub open: RwSignal<bool>,
}

#[derive(Clone, PartialEq)]
struct Group {
    section: Section,
    count: usize,
    people: Vec<Id>,
    next: bool,
}

/// A group as the server has it, as far as it was read.
#[derive(Clone)]
struct Loaded {
    section: Section,
    count: i64,
    people: Vec<Id>,
    after: Option<After>,
}

#[derive(Clone, Copy)]
struct Panel {
    shell: Shell,
    room: Room,
    /// From the server, for a public channel.
    read: RwSignal<Option<Vec<Loaded>>>,
    /// Everyone, for the others.
    few: RwSignal<Option<Vec<Id>>>,
    /// Whether those who are away are shown.
    away: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    round: StoredValue<u32>,
}

fn is_there(status: Status) -> bool {
    status != Status::Offline
}

impl Panel {
    fn public(&self) -> bool {
        let channel = self.room.channel();
        channel.is_none_or(|channel| !channel.private && !channel.kind.is_direct())
    }

    fn load(self) {
        self.round.update_value(|round| *round += 1);
        let round = self.round.get_value();
        let public = untrack(|| self.public());
        let direct = untrack(|| self.room.channel()).filter(|one| one.kind.is_direct());
        spawn_local(async move {
            let done = if let Some(direct) = direct {
                self.few.try_set(Some(direct.people));
                Ok(())
            } else if public {
                self.sections(round).await
            } else {
                let question = Readers {
                    channel: self.room.id(),
                };
                let found = self.shell.http().ask(&question).await;
                found.map(|found| {
                    // Another one can have been asked for since, and be here already.
                    if self.round.try_get_value() == Some(round) {
                        self.few.set(Some(found));
                    }
                })
            };
            if self.round.try_get_value() == Some(round) {
                self.problem.set(done.err().map(|failure| failure.message));
            }
        });
    }

    async fn sections(self, round: u32) -> Result<(), aulora_api::Failure> {
        let http = self.shell.http();
        let mut all = vec![];
        for SectionCount { section, count } in http.ask(&Sections {}).await? {
            let away = self.away.try_get_untracked() == Some(true);
            let mut read = Loaded {
                section,
                count,
                people: vec![],
                after: None,
            };
            if read.section != Section::Offline || away {
                self.page(&mut read).await?;
            }
            all.push(read);
        }
        if self.round.try_get_value() == Some(round) {
            self.read.set(Some(all));
        }
        Ok(())
    }

    /// The next people of a group.
    async fn page(self, read: &mut Loaded) -> Result<(), aulora_api::Failure> {
        let question = Directory {
            section: read.section.clone(),
            search: None,
            after: read.after.take(),
        };
        let page = self.shell.http().ask(&question).await?;
        read.people
            .extend(page.items.iter().map(|person| person.user.clone()));
        workspace().meet(page.items);
        read.after = page.next;
        Ok(())
    }

    fn more(self, section: Section) {
        let round = self.round.get_value();
        let read = self.read.with_untracked(|all| {
            let mut all = all.iter().flatten();
            all.find(|read| read.section == section).cloned()
        });
        let Some(mut read) = read else { return };
        spawn_local(async move {
            let done = self.page(&mut read).await;
            if self.round.try_get_value() != Some(round) {
                return;
            }
            match done {
                Ok(()) => self.read.update(|all| {
                    let mut all = all.iter_mut().flatten();
                    if let Some(own) = all.find(|own| own.section == read.section) {
                        *own = read;
                    }
                }),
                Err(failure) => self.problem.set(Some(failure.message)),
            }
        });
    }

    fn groups(self) -> Option<Vec<Group>> {
        let workspace = workspace();
        if self.public() {
            let all = self.read.get()?;
            let group = |read: Loaded| Group {
                section: read.section,
                count: usize::try_from(read.count).unwrap_or(0),
                people: read.people,
                next: read.after.is_some(),
            };
            return Some(all.into_iter().map(group).collect());
        }
        let few = self.few.get()?;
        let present = |user: Id| {
            // Asking for the name also brings the rest.
            let name = workspace.name(&user);
            let status = workspace.presence(&user).map(|presence| presence.status);
            let roles = workspace.members().with(|members| {
                let member = members.get(&user).and_then(Option::as_ref);
                member.map(|member| member.roles.clone())
            });
            Present {
                user,
                name,
                there: status.is_some_and(is_there),
                roles: roles.unwrap_or_default(),
            }
        };
        let few: Vec<Present> = few.into_iter().map(present).collect();
        let found = workspace.roles().with(|roles| groups(few, roles));
        let group = |(section, people): (Section, Vec<Id>)| Group {
            section,
            count: people.len(),
            people,
            next: false,
        };
        Some(found.into_iter().map(group).collect())
    }
}

fn title(section: &Section) -> String {
    match section {
        Section::Role(id) => workspace().roles().with(|roles| {
            let role = roles.iter().find(|role| role.id == *id);
            role.map_or_else(|| "Online".to_owned(), |role| role.name.clone())
        }),
        Section::Offline => "Offline".into(),
        Section::Online | Section::All => "Online".into(),
    }
}

/// Draws the panel of the channel in the context.
pub fn here(shell: Shell) -> AnyView {
    let Some(Beside { room, open }) = use_context::<Beside>() else {
        return ().into_any();
    };
    let panel = Panel {
        shell,
        room,
        read: RwSignal::new(None),
        few: RwSignal::new(None),
        away: RwSignal::new(false),
        problem: RwSignal::new(None),
        round: StoredValue::new(0),
    };
    // Another kind of channel, or someone was added to a conversation.
    let kind = move || {
        let channel = room.channel();
        channel.map(|channel| (channel.private, channel.people))
    };
    follow(kind, move || panel.load());
    // The server says who has come or gone, and only it can group and count.
    let states = Memo::new(move |_| {
        let all = panel.read.get().unwrap_or_default();
        let people = all.into_iter().flat_map(|read| read.people);
        let state = |user: Id| {
            let there = workspace().presence(&user);
            (there.is_some_and(|there| is_there(there.status)), user)
        };
        people.map(state).collect::<Vec<(bool, Id)>>()
    });
    let waiting = StoredValue::new(false);
    Effect::new(move |before: Option<Vec<(bool, Id)>>| {
        let now = states.get();
        let changed = before.is_some_and(|before| {
            let gone = |(there, user): &(bool, Id)| {
                now.iter().any(|(now, own)| own == user && now != there)
            };
            before.iter().any(gone)
        });
        if changed && !waiting.get_value() {
            waiting.set_value(true);
            spawn_local(async move {
                pause(GATHER).await;
                if waiting.try_set_value(false).is_none() {
                    panel.load();
                }
            });
        }
        now
    });
    let looking = set_interval_with_handle(
        move || {
            if untrack(|| panel.public()) && !document().hidden() {
                panel.load();
            }
        },
        AGAIN,
    )
    .ok();
    on_cleanup(move || {
        if let Some(looking) = looking {
            looking.clear();
        }
    });
    let found = Memo::new(move |_| panel.groups());
    let sections = Memo::new(move |_| {
        let all = found.get().unwrap_or_default();
        all.into_iter()
            .map(|group| group.section)
            .collect::<Vec<Section>>()
    });
    let heading = fresh_id("here");
    let titled = heading.clone();
    let toggle = move |_| {
        panel.away.update(|away| *away = !*away);
        if panel.away.get_untracked() && untrack(|| panel.public()) {
            panel.load();
        }
    };
    let section = move |own: Section| {
        let heading = fresh_id("group");
        let own = StoredValue::new(own);
        let group = Memo::new(move |_| {
            found.with(|found| {
                let mut found = found.iter().flatten();
                found
                    .find(|group| own.with_value(|own| group.section == *own))
                    .cloned()
            })
        });
        let offline = own.with_value(|own| *own == Section::Offline);
        let count = move || group.with(|group| group.as_ref().map_or(0, |group| group.count));
        let people = move || {
            let shown = !offline || panel.away.get();
            let group = group.get().filter(|_| shown);
            group.map(|group| group.people).unwrap_or_default()
        };
        let next = move || {
            let more = group.with(|group| group.as_ref().is_some_and(|group| group.next));
            more && (!offline || panel.away.get())
        };
        let name = move || own.with_value(title);
        view! {
            <section aria-labelledby=heading.clone()>
                <h3 id=heading.clone()>
                    {name} " " <span class="hint">{count}</span>
                    <Show when=move || offline>
                        <button
                            class="icon-button"
                            type="button"
                            aria-expanded=move || panel.away.get().to_string()
                            aria-label="Show who is offline"
                            data-tip="Show who is offline"
                            on:click=toggle
                        >
                            {move || {
                                icon(if panel.away.get() { icons::DOWN } else { icons::RIGHT })
                            }}
                        </button>
                    </Show>
                </h3>
                <ul role="list" aria-labelledby=heading.clone()>
                    <For each=people key=Clone::clone children=person />
                </ul>
                <Show when=next>
                    <button
                        class="link"
                        type="button"
                        on:click=move |_| panel.more(own.get_value())
                    >
                        "Show more"
                    </button>
                </Show>
            </section>
        }
    };
    view! {
        <aside class="here" aria-labelledby=titled>
            <header>
                <h2 id=heading>"Who is here"</h2>
                <IconButton
                    icon=icons::CLOSE
                    label="Close the list"
                    on_click=Callback::new(move |()| open.set(false))
                />
            </header>
            <p class="problem" role="alert">
                {move || panel.problem.get()}
            </p>
            <Show when=move || {
                found.with(Option::is_none) && panel.problem.with(Option::is_none)
            }>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <For each=move || sections.get() key=Clone::clone children=section />
        </aside>
    }
    .into_any()
}

fn person(user: Id) -> impl IntoView {
    let (named, seen, said) = (user.clone(), user.clone(), user.clone());
    let presence = Memo::new(move |_| workspace().presence(&seen));
    let state = move || {
        let status = presence.with(|presence| presence.as_ref().map(|one| one.status));
        match status {
            Some(Status::Online) => ("online", "Online"),
            Some(Status::Idle) => ("idle", "Away"),
            Some(Status::Dnd) => ("dnd", "Do not disturb"),
            Some(Status::Offline) | None => ("offline", "Offline"),
        }
    };
    let text = move || {
        let now = workspace().shell().live().server_time();
        presence.with(|presence| {
            let text = presence.as_ref()?.text.as_ref()?;
            let holds = text.until.is_none_or(|until| until > now);
            holds.then(|| text.text.clone())
        })
    };
    view! {
        <li>
            <a
                href=Route::Person(user).to_string()
                aria-label=move || format!("{}, {}", workspace().name(&said), state().1)
            >
                <span class="state" data-state=move || state().0></span>
                <span class="title">{move || workspace().name(&named)}</span>
            </a>
            {move || text().map(|text| view! { <p class="hint preview">{text}</p> })}
        </li>
    }
}
