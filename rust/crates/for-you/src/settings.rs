//! The settings for notices: on this device, in a workspace, and in each channel.

use std::rc::Rc;

use aulora_api::{
    notifications::{Dnd, Level, Mute},
    people::Choice,
};
use aulora_client_notices::{Chosen, Content, Cue, Edit, Joins, Same, Scope, Sounds};
use aulora_feature::{HostAccount as _, numbered};
use aulora_ui_gpui::{
    Field,
    features::{Feature, Host, Manifest, Screen},
    kit::{self, Kind as Look},
};
use aulora_workspace::Route;
use gpui::{
    AnyView, App, Context, Div, Entity, FocusHandle, Role, SharedString, Stateful, Subscription,
    Window, div, prelude::*,
};
use jiff::{Zoned, tz::TimeZone};

use crate::{Model, time};

const NAME: &str = "Notifications";
const HOUR: i64 = 3_600_000;
type Switched = fn(&mut Sounds) -> &mut bool;
/// In the order and with the words of 1.x and of the phones. The last three are for someone who
/// is in a call, and no notice brings them.
const SOUNDS: [(&str, &str, Switched, Option<Cue>); 6] = [
    (
        "message",
        "Messages",
        |own| &mut own.message,
        Some(Cue::Message),
    ),
    (
        "mention",
        "Mentions",
        |own| &mut own.mention,
        Some(Cue::Mention),
    ),
    (
        "ring",
        "Incoming call",
        |own| &mut own.ring,
        Some(Cue::Ring),
    ),
    ("connected", "Call connects", |own| &mut own.connected, None),
    ("joined", "Someone joins", |own| &mut own.joined, None),
    ("left", "Someone leaves", |own| &mut own.left, None),
];
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

pub(crate) struct Notifications(pub Entity<Model>);

impl Feature for Notifications {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "notifications",
            name: NAME,
            glyph: "wave",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| NAME.into())
    }

    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let model = self.0.clone();
        Rc::new(Page(cx.new(|cx| Settings::new(model, host, cx))))
    }
}

struct Page(Entity<Settings>);

impl Screen for Page {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn revision(&self, _: &App) -> u64 {
        0
    }
}

struct Settings {
    model: Entity<Model>,
    host: Host,
    focus: FocusHandle,
    from: Field,
    to: Field,
    /// The channel or category that is open for changes.
    chosen: Option<Scope>,
    _follows: [Subscription; 3],
}

fn small(words: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(kit::small())
        .child(words.into())
}

/// Minutes after midnight, as people write them.
fn clock(text: &str) -> Option<u16> {
    let (hours, minutes) = text.trim().split_once([':', '.'])?;
    let part = |text: &str, most: u16| text.parse().ok().filter(|own: &u16| *own < most);
    if minutes.len() != 2 {
        return None;
    }
    Some(part(hours, 24)? * 60 + part(minutes, 60)?)
}

fn written(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The phones have the same words.
const MEANT: &str = "What is meant for you";
const MEANT_IS: &str = "What is meant for you: Mentions, conversations and calls.";

fn level_name(level: Option<Level>, workspace: bool) -> &'static str {
    match level {
        Some(Level::All) => "All messages",
        Some(Level::Mentions) => MEANT,
        Some(Level::Nothing) => "Nothing",
        None if workspace => "All messages",
        None => "As the workspace",
    }
}

/// What is chosen, in few words for a list.
fn summary(chosen: &Chosen, now: i64) -> String {
    let level = match chosen.level {
        Same::Yes(level) => level_name(level, false),
        Same::Mixed => "Mixed",
    };
    let muted = match chosen.mute {
        Same::Yes(Some(mute)) if mute.applies(now) => ", muted",
        Same::Mixed => ", some muted",
        Same::Yes(_) => "",
    };
    let saving = if chosen.saving { ", not saved yet" } else { "" };
    format!("{level}{muted}{saving}")
}

type Act = Box<dyn Fn(&mut Settings, &mut Context<Settings>)>;

/// One of several answers to one question.
struct Answer {
    name: SharedString,
    on: bool,
    /// Without it, the answer is there and can't be given now. Say why beside it.
    offered: bool,
    act: Act,
}

fn answer(
    name: impl Into<SharedString>,
    on: bool,
    act: impl Fn(&mut Settings, &mut Context<Settings>) + 'static,
) -> Answer {
    Answer {
        name: name.into(),
        on,
        offered: true,
        act: Box::new(act),
    }
}

impl Settings {
    fn new(model: Entity<Model>, host: Host, cx: &mut Context<Self>) -> Self {
        let hours = model.read(cx).settings().hours;
        let field = |name: &str, label: &'static str, minutes: u16, cx: &mut Context<Self>| {
            let id = host.control_id(&format!("notifications.{name}"));
            let field = Field::line(id, label, cx).placeholder("22:00", cx);
            field.set_value(written(minutes), cx);
            field
        };
        let from = field("from", "Quiet from", hours.from, cx);
        let to = field("to", "Quiet until", hours.to, cx);
        Self {
            _follows: [
                cx.observe(&model, |_, _, cx| cx.notify()),
                from.observe(cx, |this, cx| this.take_hours(cx)),
                to.observe(cx, |this, cx| this.take_hours(cx)),
            ],
            model,
            host,
            focus: cx.focus_handle().tab_stop(true),
            from,
            to,
            chosen: None,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("notifications.{name}"))
    }

    fn account(&self, cx: &App) -> Option<u64> {
        Some(self.host.account(cx)?.number())
    }

    fn set(
        &self,
        change: impl FnOnce(&mut aulora_client_notices::Settings),
        cx: &mut Context<Self>,
    ) {
        self.model.update(cx, |model, cx| model.set(change, cx));
    }

    fn choose(&self, edit: &Edit, cx: &mut Context<Self>) {
        if let Some(account) = self.account(cx) {
            self.model
                .update(cx, |model, cx| model.choose(account, edit, cx));
        }
    }

    /// The hours count as soon as both are times.
    fn take_hours(&mut self, cx: &mut Context<Self>) {
        let hours = clock(&self.from.value(cx)).zip(clock(&self.to.value(cx)));
        if let Some((from, to)) = hours {
            self.set(
                |own| {
                    own.hours.from = from;
                    own.hours.to = to;
                },
                cx,
            );
        }
        cx.notify();
    }

    // Parts of the page.

    fn switch(
        &self,
        id: &str,
        name: &'static str,
        on: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        // The word, and not only a color or a position, says which it is.
        let words = if on { "On" } else { "Off" };
        kit::frame(colors, self.id(id), name)
            .role(Role::Switch)
            .aria_toggled(on.into())
            .w_full()
            .min_h(kit::space(10))
            .px_3()
            .gap_3()
            .bg(kit::color(colors.surface_2))
            .child(div().flex_1().min_w_0().child(name))
            .child(small(words))
            .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
    }

    fn answers(
        &self,
        id: &str,
        question: impl Into<SharedString>,
        answers: Vec<Answer>,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.host.colors(cx);
        let question = question.into();
        let answers = answers.into_iter().enumerate().map(|(at, one)| {
            let own = self.id(&format!("{id}.{at}"));
            let act = one.act;
            let mark = if one.on { "✓ " } else { "" };
            kit::button(
                colors,
                own,
                format!("{mark}{}", one.name),
                Look::Other,
                one.offered,
            )
            .role(Role::RadioButton)
            .aria_label(one.name)
            .aria_toggled(one.on.into())
            .when(one.on, |x| x.border_color(kit::color(colors.control)))
            .when(one.offered, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
            })
        });
        let answers: Vec<_> = answers.collect();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(kit::muted(colors, question.clone()))
            .child(
                div()
                    .id(self.id(id))
                    .role(Role::RadioGroup)
                    .aria_label(question)
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(answers),
            )
    }

    fn device(&self, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let own = self.model.read(cx).settings().clone();
        let content = [
            ("Everything", Content::Full),
            ("Only who and where", Content::Who),
            ("Nothing", Content::Nothing),
        ];
        let content = content.map(|(name, content)| {
            answer(name, own.content == content, move |this, cx| {
                this.set(|own| own.content = content, cx);
            })
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(kit::section(self.id("device"), "On this device"))
            .child(
                self.switch("on", "Show notifications", own.on, cx, |this, cx| {
                    this.set(|own| own.on = !own.on, cx)
                }),
            )
            .when(!own.on, |x| {
                let words = "While this is off, nothing is shown or heard here, also no calls.";
                x.child(kit::status(colors, self.id("off"), words, false))
            })
            .child(self.answers("content", "What they show", content.into(), cx))
            .child(self.switch(
                "badge",
                "Number on the app’s icon",
                own.badge,
                cx,
                |this, cx| this.set(|own| own.badge = !own.badge, cx),
            ))
            .child(kit::section(self.id("sounds"), "Sounds"))
            .children(self.sounds(cx))
            .child(kit::section(self.id("quiet"), "Quiet times"))
            .children(self.quiet(w, cx))
            .child(kit::note(
                colors,
                self.id("only-here"),
                "These are only for this device. During quiet times messages still count.",
            ))
    }

    fn sounds(&self, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let mut sounds = self.model.read(cx).settings().sounds;
        let heard = sounds.volume > 0;
        let rows = SOUNDS.map(|(id, name, of, cue)| {
            let on = *of(&mut sounds);
            let switch = self.switch(&format!("sound.{id}"), name, on, cx, move |this, cx| {
                this.set(
                    |own| {
                        let own = of(&mut own.sounds);
                        *own = !*own;
                    },
                    cx,
                );
            });
            // Those in a call belong to whoever plays them.
            let play = cue.map(|cue| {
                let play = self.id(&format!("play.{id}"));
                kit::button(colors, play, "Listen", Look::Quiet, heard)
                    .aria_label(format!("Listen to the sound for {}", name.to_lowercase()))
                    .when(!heard, |x| x.aria_description("The volume is silent."))
                    .when(heard, |x| {
                        x.on_click(cx.listener(move |this, _, _, cx| {
                            let model = this.model.clone();
                            model.update(cx, |model, cx| model.preview(cue, cx));
                        }))
                    })
            });
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(switch))
                .children(play)
        });
        let volume = [0_u8, 25, 50, 70, 100].map(|volume| {
            let name = if volume == 0 {
                "Silent".to_owned()
            } else {
                format!("{volume}%")
            };
            answer(name, sounds.volume == volume, move |this, cx| {
                this.set(|own| own.sounds.volume = volume, cx);
            })
        });
        let volume = self.answers("volume", "Volume", volume.into(), cx);
        rows.into_iter().chain([volume]).collect()
    }

    fn quiet(&self, w: &Window, cx: &Context<Self>) -> Vec<Div> {
        let colors = self.host.colors(cx);
        let own = self.model.read(cx).settings().clone();
        let zone = TimeZone::system();
        let now = Zoned::now();
        let unix = now.timestamp().as_millisecond();
        let until = self.model.read(cx).quiet_until(cx);
        let words = until.map_or("Not quiet now.".to_owned(), |until| {
            format!("Quiet until {}.", time::words(until, unix, &zone))
        });
        let state = kit::status(colors, self.id("quiet.now"), words, false);
        let paused = own.paused_until.is_some_and(|until| until > unix);
        let pause = |id: &str, name: &'static str, until: Option<i64>| {
            kit::button(colors, self.id(id), name, Look::Other, true).on_click(
                cx.listener(move |this, _, _, cx| this.set(|own| own.paused_until = until, cx)),
            )
        };
        let pauses = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(pause(
                "pause.30",
                "Pause for 30 minutes",
                Some(unix + HOUR / 2),
            ))
            .child(pause("pause.60", "Pause for an hour", Some(unix + HOUR)))
            .child(pause("pause.day", "Pause until 8:00", time::morning(&now)))
            .when(paused, |x| {
                x.child(pause("pause.end", "End the pause", None))
            });
        let hours = self.switch("hours", "Quiet hours", own.hours.on, cx, |this, cx| {
            this.set(|own| own.hours.on = !own.hours.on, cx)
        });
        let mut all = vec![div().child(state), pauses, div().child(hours)];
        if own.hours.on {
            let good = clock(&self.from.value(cx)).is_some() && clock(&self.to.value(cx)).is_some();
            let problem = (!good).then(|| {
                let words = "Write both as hours and minutes, such as 22:00.";
                kit::status(colors, self.id("hours.problem"), words, true)
            });
            let days = DAYS.into_iter().enumerate().map(|(at, name)| {
                let on = own.hours.days >> at & 1 == 1;
                let mark = if on { "✓ " } else { "" };
                let id = self.id(&format!("day.{at}"));
                kit::button(
                    colors,
                    id,
                    format!("{mark}{}", &name[..3]),
                    Look::Other,
                    true,
                )
                .role(Role::CheckBox)
                .aria_label(name)
                .aria_toggled(on.into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|own| own.hours.days ^= 1 << at, cx);
                }))
            });
            let days: Vec<_> = days.collect();
            all.push(
                div()
                    .flex()
                    .gap_4()
                    .child(self.from.show(colors, w, cx))
                    .child(self.to.show(colors, w, cx)),
            );
            all.push(div().children(problem));
            all.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(kit::note(colors, self.id("begin"), "They begin on"))
                    .child(
                        div()
                            .id(self.id("days"))
                            .role(Role::Group)
                            .aria_label("Quiet hours begin on")
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(days),
                    ),
            );
        }
        let ring = self.switch(
            "calls",
            "Calls ring in quiet times",
            own.calls_ring,
            cx,
            |this, cx| this.set(|own| own.calls_ring = !own.calls_ring, cx),
        );
        all.push(div().child(ring));
        all
    }

    /// The questions about one place: how much, and whether it is muted.
    fn place(&self, id: &str, scope: &Scope, chosen: &Chosen, now: i64, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let whole = *scope == Scope::Workspace;
        let levels = [
            None,
            Some(Level::All),
            Some(Level::Mentions),
            Some(Level::Nothing),
        ];
        let levels = levels.into_iter().filter(|level| !whole || level.is_some());
        let levels = levels.map(|level| {
            let on = match chosen.level {
                Same::Yes(own) if whole => own.unwrap_or_default() == level.unwrap_or_default(),
                Same::Yes(own) => own == level,
                Same::Mixed => false,
            };
            let scope = scope.clone();
            let refused = level == Some(Level::All) && chosen.joins == Joins::Refused;
            Answer {
                offered: !refused,
                ..answer(level_name(level, whole), on, move |this, cx| {
                    this.choose(&Edit::Level(scope.clone(), level), cx);
                })
            }
        });
        let levels = self.answers(&format!("{id}.level"), "Notify about", levels.collect(), cx);
        let muted = match chosen.mute {
            Same::Yes(mute) => Some(mute.filter(|mute| mute.applies(now))),
            Same::Mixed => None,
        };
        let mutes = [
            ("Not muted", None),
            ("For an hour", Some(HOUR)),
            ("For 8 hours", Some(8 * HOUR)),
        ];
        let mutes = mutes.into_iter().map(|(name, after)| {
            let on = after.is_none() && muted == Some(None);
            let scope = scope.clone();
            answer(name, on, move |this, cx| {
                // From the moment of the click, by the server's clock.
                let account = this.account(cx).and_then(|account| numbered(account, cx));
                let Some(access) = account else { return };
                let mute = after.map(|after| Mute::Until(access.server_time(cx) + after));
                this.choose(&Edit::Mute(scope.clone(), mute), cx);
            })
        });
        let own = scope.clone();
        let forever = answer(
            "Until I change it",
            muted == Some(Some(Mute::Forever)),
            move |this, cx| {
                this.choose(&Edit::Mute(own.clone(), Some(Mute::Forever)), cx);
            },
        );
        let mutes = mutes.chain([forever]).collect();
        let mutes = self.answers(&format!("{id}.mute"), "Mute", mutes, cx);
        let until = match muted {
            Some(Some(Mute::Until(at))) => {
                let at = time::words(at, now, &TimeZone::system());
                Some(format!("Muted until {at}."))
            }
            _ => None,
        };
        let everyone = match chosen.no_broadcasts {
            Same::Yes(no) => !no.unwrap_or_default(),
            // One press makes them the same.
            Same::Mixed => false,
        };
        let own = scope.clone();
        let everyone = self.switch(
            &format!("{id}.everyone"),
            "@everyone and @here",
            everyone,
            cx,
            move |this, cx| {
                this.choose(&Edit::NoBroadcasts(own.clone(), Some(everyone)), cx);
            },
        );
        let differ = [
            chosen.level == Same::Mixed,
            chosen.mute == Same::Mixed,
            chosen.no_broadcasts == Same::Mixed,
        ];
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(differ.contains(&true), |x| {
                let own = self.id(&format!("{id}.differ"));
                x.child(kit::note(colors, own, "Its channels differ now."))
            })
            .child(levels)
            .children(chosen.joins.words().map(|words| {
                let own = self.id(&format!("{id}.joins"));
                kit::note(colors, own, words)
            }))
            .child(kit::note(colors, self.id(&format!("{id}.meant")), MEANT_IS))
            .child(mutes)
            .children(until.map(|words| kit::note(colors, self.id(&format!("{id}.until")), words)))
            .child(everyone)
            .when(chosen.saving, |x| {
                let words = "Not saved yet. This is sent as soon as there is a connection.";
                x.child(kit::status(
                    colors,
                    self.id(&format!("{id}.saving")),
                    words,
                    false,
                ))
            })
    }

    fn workspace(&self, account: u64, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let access = numbered(account, cx)?;
        let now = access.server_time(cx);
        let name = access.workspace(cx)?.name().to_owned();
        let model = self.model.read(cx);
        let title = kit::section(self.id("workspace"), format!("In {name}, on all devices"));
        let part = div().flex().flex_col().gap_3().child(title);
        let Some(chosen) = model.chosen(account, &Scope::Workspace, cx) else {
            let words = "Your choices aren’t here yet.";
            return Some(part.child(kit::status(colors, self.id("waits"), words, false)));
        };
        let choices = model.choices(account)?;
        let dnd = choices.status() == Some(Choice::Dnd);
        let silences = [
            ("Only @everyone and @here", Dnd::Broadcasts),
            ("Everything but calls", Dnd::AllButCalls),
            ("Everything", Dnd::Everything),
        ];
        let silences = silences.map(|(name, silences)| {
            answer(name, choices.dnd() == silences, move |this, cx| {
                this.choose(&Edit::Dnd(silences), cx);
            })
        });
        let (reviews, connections) = (choices.no_reviews(), choices.no_connections());
        let saving = choices.is_saving();
        Some(
            part.child(self.place("whole", &Scope::Workspace, &chosen, now, cx))
                .child(self.switch(
                    "reviews",
                    "Reviews that wait for you on GitHub",
                    !reviews,
                    cx,
                    move |this, cx| this.choose(&Edit::NoReviews(!reviews), cx),
                ))
                .child(self.switch(
                    "connections",
                    "Services that have to be connected again",
                    !connections,
                    cx,
                    move |this, cx| this.choose(&Edit::NoConnections(!connections), cx),
                ))
                .child(
                    self.switch("dnd", "Do Not Disturb", dnd, cx, move |this, cx| {
                        let choice = if dnd { Choice::Automatic } else { Choice::Dnd };
                        this.choose(&Edit::Status(choice), cx);
                    }),
                )
                .child(self.answers("silences", "Do Not Disturb silences", silences.into(), cx))
                .when(saving, |x| {
                    let words = "Not saved yet.";
                    x.child(kit::status(colors, self.id("saving"), words, false))
                }),
        )
    }

    fn channels(&self, account: u64, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let access = numbered(account, cx)?;
        let now = access.server_time(cx);
        let lists = &access.workspace(cx)?.lists;
        let model = self.model.read(cx);
        let mut rows = vec![];
        for group in lists.groups() {
            let whole = match &group.kind {
                aulora_account::GroupKind::Category(id) => Some(Scope::Category(id.clone())),
                _ => None,
            };
            let title = group.title.clone();
            let own = group.channels.into_iter();
            let own = own.map(|one| (Scope::Channel(one.id.clone()), one.title));
            let whole = whole.map(|scope| (scope, format!("All of {title}")));
            for (scope, name) in whole.into_iter().chain(own) {
                let Some(chosen) = model.chosen(account, &scope, cx) else {
                    continue;
                };
                let key = match &scope {
                    Scope::Workspace => "workspace".to_owned(),
                    Scope::Channel(id) => format!("channel.{id}"),
                    Scope::Category(id) => format!("category.{id}"),
                };
                let open = self.chosen.as_ref() == Some(&scope);
                let words = summary(&chosen, now);
                let spoken = format!("{name}, {words}");
                let own = scope.clone();
                let row = kit::frame(colors, self.id(&key), spoken)
                    .aria_expanded(open)
                    .w_full()
                    .min_h(kit::space(8))
                    .px_3()
                    .gap_3()
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(small(words))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let open = this.chosen.as_ref() == Some(&own);
                        this.chosen = (!open).then(|| own.clone());
                        cx.notify();
                    }));
                rows.push(div().child(row));
                if open {
                    let place = self.place(&key, &scope, &chosen, now, cx).px_3().pb_4();
                    let later = matches!(scope, Scope::Category(_)).then(|| {
                        let words = "A channel that is added later follows the workspace.";
                        kit::note(colors, self.id(&format!("{key}.later")), words)
                    });
                    rows.push(place.children(later));
                }
            }
        }
        let title = kit::section(self.id("channels"), "Channels and conversations");
        let part = div().flex().flex_col().gap_1().child(title);
        Some(part.children(rows))
    }
}

impl Render for Settings {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let account = self.account(cx);
        let column = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(kit::space(160))
            .gap_6()
            .child(kit::title(self.id("title"), NAME))
            .child(self.device(w, cx))
            .when(account.is_none(), |x| {
                let words = "Sign in on this server to choose what it tells you.";
                let colors = self.host.colors(cx);
                x.child(kit::status(colors, self.id("nobody"), words, false))
            })
            .children(account.and_then(|account| self.workspace(account, cx)))
            .children(account.and_then(|account| self.channels(account, cx)));
        kit::page(self.id("page"), NAME)
            .track_focus(&self.focus)
            .child(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_can_be_written_in_two_ways() {
        assert_eq!(clock("22:00"), Some(1_320));
        assert_eq!(clock(" 7.30 "), Some(450));
        for bad in ["", "22", "24:00", "7:5", "7:60", "a:00", "07:000"] {
            assert_eq!(clock(bad), None, "{bad}");
        }
        assert_eq!(written(450), "07:30");
        assert_eq!(clock(&written(1_439)), Some(1_439));
    }
}
