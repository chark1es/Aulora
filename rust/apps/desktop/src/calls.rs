//! Calls: the one that someone is in, which all windows share, whoever calls, and the page
//! with those of a server. `aulora-calls` does the work.
use crate::{
    disk,
    people::{CallsMoved, People, id_of},
};
use aulora_account::Account;
use aulora_api::{Code, Command as Change, Id, meetings::Meeting};
use aulora_calls::{Unsent, words};
use aulora_for_you::Model as Alerts;
use aulora_from_1x::Part;
use aulora_media::{
    audio::{Ringing, device::AudioHost},
    control::{JoinTarget, Participant, UserId},
    engine::{CallView, Command, Phase},
    quality::Stage,
    session::TranscriptNotice,
    settings::Settings,
    share::ShareHost,
    video::covers::Own,
};
use aulora_ui_connections::{Hosted, Waiting};
use aulora_ui_gpui::{
    CallRequest, CallState, Shell,
    diagnostics::{Level, record},
    features::{Feature, Host, Manifest, Screen},
};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyView, App, AppContext, Context, Entity, EntityId, EventEmitter, FocusHandle, SharedString,
    Subscription, Task, WindowHandle,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Write as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

mod above;
mod before;
mod cover;
mod float;
mod page;
mod pictures;
mod removed;
mod share;
#[cfg(test)]
mod tests;
mod tuning;

use above::Above;
pub use above::BackToCall;
pub use float::Float;
use page::CallsView;
use pictures::Pictures;

/// A full disk leaves the file as it was.
fn write(file: &Path, settings: &Settings) -> io::Result<()> {
    let beside = file.with_extension("new");
    let mut new = File::create(&beside)?;
    new.write_all(&serde_json::to_vec(settings)?)?;
    new.sync_all()?;
    drop(new);
    fs::rename(&beside, file)
}

/// The same. Whether it worked, and Diagnostics has the reason.
fn save(file: &Path, settings: &Settings) -> bool {
    let written = write(file, settings);
    if let Err(error) = &written {
        record(Level::Warning, "calls", format!("settings: {error}"));
    }
    written.is_ok()
}

pub type Screens = Arc<dyn ShareHost>;
/// What the ringtone plays on.
pub type Speakers = Arc<dyn AudioHost>;

/// The engine of a build that has one: LiveKit with this computer's devices. `own` is the
/// picture that the person has put behind themselves.
#[cfg(feature = "calls")]
pub fn engine(own: Own) -> Option<aulora_calls::MakeHosts> {
    Some(Box::new(move |control| aulora_media::engine::Hosts {
        effects: Arc::new(aulora_media::video::covers::Covers(own.clone())),
        ..aulora_media::desktop::hosts(control)
    }))
}
#[cfg(not(feature = "calls"))]
pub fn engine(_: Own) -> Option<aulora_calls::MakeHosts> {
    None
}

/// What this computer can share, for choosing it.
#[cfg(feature = "calls")]
fn screens() -> Option<Screens> {
    Some(Arc::new(aulora_media::desktop::SystemScreens))
}
#[cfg(not(feature = "calls"))]
fn screens() -> Option<Screens> {
    None
}

#[cfg(feature = "calls")]
fn speakers() -> Option<Speakers> {
    Some(Arc::new(aulora_media::desktop::SystemAudioDevices))
}
#[cfg(not(feature = "calls"))]
fn speakers() -> Option<Speakers> {
    None
}

/// Someone calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ring {
    pub number: u64,
    pub call: Id,
    pub channel: Option<Id>,
    pub words: SharedString,
}

/// Somewhere to go that needs a yes first.
#[derive(Clone, Debug)]
pub struct Asks {
    pub number: u64,
    pub target: JoinTarget,
    pub title: SharedString,
}

struct Guests {
    account: u64,
    hosted: Hosted,
    waiting: Entity<Waiting>,
    _follows: Subscription,
}

struct Written {
    account: u64,
    call: Id,
    transcript: Id,
}

/// The call that someone is in, for every window, the tray and the menus, and those that ring.
pub struct Calling {
    people: Entity<People>,
    pictures: Entity<Pictures>,
    screens: Option<Screens>,
    speakers: Option<Speakers>,
    /// The account, and what there is to show.
    now: Option<(u64, CallView)>,
    rings: Vec<Ring>,
    /// The ringtone, while it is heard, and how loud it is in percent.
    ringing: Option<(u8, Ringing)>,
    /// They say whether a call may ring now, and how loud.
    alerts: Option<Entity<Alerts>>,
    /// What they know of [`Self::rings_itself`].
    told: bool,
    /// It turned out that this computer can't play the ringtone now.
    is_mute: bool,
    /// Goes while there is a call, for its length, and while one rings, for its end.
    seconds: Option<Task<()>>,
    /// The tabs in which the notice about the transcript is on the screen.
    noticing: HashSet<EntityId>,
    /// How loud others are, where it isn't as they come.
    volumes: HashMap<UserId, f32>,
    /// Whose names were asked for.
    met: HashSet<(u64, Id)>,
    /// What a poor connection did to their camera, once they have read it and leave it so.
    accepted: Option<Stage>,
    /// Why the server didn't do the last thing about someone else.
    refused: Option<SharedString>,
    /// The meeting that the present call belongs to.
    meeting: Option<(Id, SharedString)>,
    /// Whose guests these are, and who of them waits.
    guests: Option<Guests>,
    /// The last transcript of the present call, or of the one that was before.
    written: Option<Written>,
    /// A meeting to go to, once they agree to leave the call that they are in.
    asks: Option<Asks>,
    /// The app is about to end, so nobody joins anything.
    held: bool,
    /// The small window that stays on top.
    above: Option<WindowHandle<Above>>,
    /// Where the settings are kept.
    file: Option<PathBuf>,
    /// The person's own picture behind them, and why the last one couldn't be taken.
    cover: Own,
    cover_problem: Option<&'static str>,
    /// Someone has changed the settings here, now or in an earlier run.
    is_chosen: bool,
    /// Waits until it is known what 1.x has left.
    past: Option<Subscription>,
    _follows: Subscription,
    _hears: Option<Subscription>,
}

impl EventEmitter<BackToCall> for Calling {}

impl Calling {
    pub fn new(people: Entity<People>, cx: &mut App) -> Entity<Self> {
        Self::with(people, screens(), speakers(), cx)
    }

    fn with(
        people: Entity<People>,
        screens: Option<Screens>,
        speakers: Option<Speakers>,
        cx: &mut App,
    ) -> Entity<Self> {
        let pictures = Pictures::new(people.clone(), cx);
        let folder = people.read(cx).folder();
        let file = folder.map(|folder| folder.join("calls.json"));
        let cover = people.read(cx).cover();
        cx.new(|cx: &mut Context<Self>| {
            let mut this = Self {
                _follows: cx.subscribe(&people, |this, _, _: &CallsMoved, cx| this.moved(cx)),
                past: Some(cx.observe(&people, |this, _, cx| this.take_past(cx))),
                people,
                pictures,
                screens,
                speakers,
                now: None,
                rings: vec![],
                ringing: None,
                alerts: None,
                told: false,
                is_mute: false,
                seconds: None,
                noticing: HashSet::new(),
                volumes: HashMap::new(),
                met: HashSet::new(),
                accepted: None,
                refused: None,
                meeting: None,
                guests: None,
                written: None,
                asks: None,
                held: false,
                above: None,
                file,
                cover,
                cover_problem: None,
                is_chosen: false,
                _hears: None,
            };
            this.load(cx);
            this.load_cover(cx);
            this
        })
    }

    /// Without them no call rings.
    pub fn follow_alerts(&mut self, alerts: Entity<Alerts>, cx: &mut Context<Self>) {
        self._hears = Some(cx.observe(&alerts, |this, _, cx| this.ring(cx)));
        self.alerts = Some(alerts);
        self.ring(cx);
    }

    /// The first window has opened, or the last one is gone. It matters before a call comes:
    /// see [`Self::rings_itself`].
    pub fn look_at_windows(&mut self, cx: &mut Context<Self>) {
        self.ring(cx);
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.now = self.people.read(cx).calls().view();
        // Undone, or another call.
        if self.view().is_none_or(|view| view.reduction == Stage::Full) {
            self.accepted = None;
        }
        let call = self.view().and_then(|view| view.call.as_ref());
        let call = call.map(|call| call.id.clone());
        self.pictures
            .update(cx, |pictures, cx| pictures.follow(call, cx));
        self.look_for_rings(cx);
        self.look_for_meeting(cx);
        self.look_for_guests(cx);
        self.look_for_transcript();
        if !self.is_busy() {
            self.asks = None;
        }
        self.follow_window(cx);
        self.follow_notice(cx);
        self.look_for_refusal(cx);
        self.meet(cx);
        self.count(cx);
        cx.notify();
    }

    fn view(&self) -> Option<&CallView> {
        self.now.as_ref().map(|(_, view)| view)
    }

    fn look_for_rings(&mut self, cx: &mut Context<Self>) {
        let people = self.people.read(cx);
        let now = aulora_account::now();
        let all = people.calls().ringing(people.accounts(), now);
        let rings = all.into_iter().filter_map(|(number, call)| {
            let account = people.accounts().account(number)?;
            let channel = call.channel.as_ref();
            let known = channel.and_then(|id| account.lists.channel(id));
            let title = known.map(|channel| account.lists.title(channel));
            let caller = account.lists.called(&call.initiator);
            Some(Ring {
                number,
                words: words::calling(caller, title.as_deref()).into(),
                channel: call.channel.clone(),
                call: call.id,
            })
        });
        self.rings = rings.collect();
        self.ring(cx);
    }

    /// Whether the ringtone for calls is this one's to play, so that nobody else plays another:
    /// a window is there that shows who calls, and this computer can play it. It is so during
    /// a call too, and stays silent then.
    ///
    /// The one place that decides this. Otherwise a system notice has to make the sound.
    pub fn rings_itself(&self, cx: &App) -> bool {
        let mut windows = cx.windows().into_iter();
        self.speakers.is_some()
            && !self.is_mute
            && windows.any(|window| window.downcast::<Shell>().is_some())
    }

    /// Lets the ringtone begin or end. It doesn't play into a call: the corner of the window
    /// says it there.
    fn ring(&mut self, cx: &mut Context<Self>) {
        if self.rings.is_empty() {
            // Speakers can be there again for the next one.
            self.is_mute = false;
        } else if self
            .ringing
            .as_ref()
            .is_some_and(|(_, own)| own.is_silent())
        {
            self.is_mute = true;
        }
        let Some(alerts) = self.alerts.clone() else {
            return;
        };
        let itself = self.rings_itself(cx);
        if self.told != itself {
            // At once, or for a moment both would ring, or nobody.
            self.told = itself;
            alerts.update(cx, |alerts, cx| alerts.rings_itself(itself, cx));
        }
        let is_heard = itself && !self.is_busy() && !self.rings.is_empty();
        let volume = alerts.read(cx).ringing().filter(|_| is_heard);
        if self.ringing.as_ref().map(|(volume, _)| *volume) == volume {
            return;
        }
        // The old one ends first.
        self.ringing = None;
        if let Some((volume, speakers)) = volume.zip(self.speakers.clone()) {
            let device = self.settings(cx).output_device_id.clone();
            let ringing = Ringing::start(speakers, device, f32::from(volume) / 100.);
            self.ringing = Some((volume, ringing));
        }
    }

    /// The window on top goes with the call.
    fn follow_window(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if let Some(window) = self.above.take() {
            // It tells this one that it has gone, which is busy now.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, w, _| w.remove_window());
            });
        }
    }

    fn look_for_meeting(&mut self, cx: &App) {
        self.meeting = self.now.as_ref().and_then(|(number, view)| {
            let call = Id::new(view.call.as_ref()?.id.0.as_str())?;
            aulora_ui_connections::meeting_of(*number, &call, cx)
        });
    }

    /// A call can become that of a meeting while it goes on, and then it has other guests.
    fn look_for_guests(&mut self, cx: &mut Context<Self>) {
        let found = self.now.as_ref().and_then(|(number, view)| {
            let call = view.call.as_ref()?;
            let id = Id::new(call.id.0.as_str())?;
            let hosted = match &self.meeting {
                Some((meeting, _)) => Hosted::Meeting(meeting.clone()),
                None => Hosted::Channel {
                    channel: Id::new(call.channel.as_ref()?.0.as_str())?,
                    call: id.clone(),
                },
            };
            Some((*number, id, hosted))
        });
        let known = self.guests.as_ref();
        let known = known.map(|guests| (guests.account, &guests.hosted));
        if known == found.as_ref().map(|(number, _, hosted)| (*number, hosted)) {
            return;
        }
        self.guests = found.map(|(account, call, hosted)| {
            let waiting = cx.new(|cx| Waiting::new(account, call, cx));
            Guests {
                _follows: cx.observe(&waiting, |_, _, cx| cx.notify()),
                account,
                hosted,
                waiting,
            }
        });
    }

    /// The call or the meeting whose guests this person may bring or answer for.
    fn hosted(&self, cx: &App) -> Option<&Hosted> {
        let guests = self.guests.as_ref()?;
        let concerns = guests.waiting.read(cx).concerns();
        concerns.then_some(&guests.hosted)
    }

    /// The transcript stays after the call, because that is when people read it.
    fn look_for_transcript(&mut self) {
        let Some((account, view)) = &self.now else {
            return;
        };
        let Some(call) = view
            .call
            .as_ref()
            .and_then(|call| Id::new(call.id.0.as_str()))
        else {
            return;
        };
        let about = view.transcription.as_ref();
        if let Some(transcript) = about.and_then(|about| Id::new(about.transcript.0.as_str())) {
            self.written = Some(Written {
                account: *account,
                call,
                transcript,
            });
        } else if self.written.as_ref().is_some_and(|it| it.call != call) {
            self.written = None;
        }
    }

    /// The transcript of the present or the last call of this account.
    fn written(&self, account: u64) -> Option<&Id> {
        let written = self.written.as_ref().filter(|it| it.account == account);
        written.map(|it| &it.transcript)
    }

    fn put_away_transcript(&mut self, cx: &mut Context<Self>) {
        self.written = None;
        cx.notify();
    }

    /// Says that guests wait, while some do.
    fn guests_wait(&self, cx: &App) -> Option<SharedString> {
        let words = self.guests.as_ref()?.waiting.read(cx).words()?;
        Some(format!("{words}.").into())
    }

    fn look_for_refusal(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.now.as_ref().map(|(number, _)| *number) else {
            self.refused = None;
            return;
        };
        let refused = self
            .people
            .update(cx, |people, _| people.calls_mut().take_refused(number));
        if let Some(failure) = refused {
            self.refused = Some(match failure.code {
                Code::Denied => "You may not do that.".into(),
                Code::NotFound => "That isn’t in the call any more.".into(),
                // Such as that there is no speech model yet.
                Code::Conflict if !failure.message.is_empty() => failure.message.into(),
                _ => "The server couldn’t do that. Try again.".into(),
            });
        }
    }

    /// Asks once for the names of those in calls. Most people aren't in any list yet.
    fn meet(&mut self, cx: &mut Context<Self>) {
        let mut new = BTreeMap::<u64, Vec<Id>>::new();
        let people = self.people.read(cx);
        for account in people.accounts().all() {
            let number = account.number;
            let calls = people.calls().of(number).into_iter();
            for call in calls.flat_map(|calls| calls.live()) {
                let members = call.participants.iter().filter(|row| row.guest.is_none());
                let everyone = members.map(|row| &row.user).chain([&call.initiator]);
                for user in everyone {
                    if self.met.insert((number, user.clone())) {
                        new.entry(number).or_default().push(user.clone());
                    }
                }
            }
        }
        if new.is_empty() {
            return;
        }
        self.people.update(cx, |people, cx| {
            for (number, users) in new {
                people.meet(number, users, cx);
            }
        });
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let runs = self.view().is_some_and(|view| view.call.is_some());
        if !runs && self.rings.is_empty() {
            self.seconds = None;
        } else if self.seconds.is_none() {
            self.seconds = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let counted = this.update(cx, |this, cx| {
                        this.look_for_rings(cx);
                        this.look_for_meeting(cx);
                        this.look_for_guests(cx);
                        cx.notify();
                    });
                    if counted.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// For the bar, the tray and the menus.
    pub fn shown(&self, cx: &App) -> Option<aulora_ui_gpui::Call> {
        let (number, view) = self.now.as_ref()?;
        let call = view.call.as_ref()?;
        let account = self.people.read(cx).accounts().account(*number)?;
        let channel = call.channel.as_ref().and_then(|id| Id::new(id.0.as_str()));
        Some(aulora_ui_gpui::Call {
            state: CallState {
                active: true,
                muted: view.media.muted,
                deafened: view.media.deafened,
            },
            place: self.place(account, channel.as_ref()),
            server: id_of(account)?,
            route: home()?,
            elapsed: elapsed(account, call.started_at),
            push_to_talk: self.settings(cx).push_to_talk,
        })
    }

    /// What the present call is called: its meeting, or where it is.
    fn place(&self, account: &Account, channel: Option<&Id>) -> SharedString {
        let meeting = self.meeting.as_ref().map(|(_, title)| title.clone());
        meeting.unwrap_or_else(|| place(account, channel))
    }

    /// Someone goes to a meeting, or its door has opened. True if they are on their way, and
    /// false if they are asked about the call that they are in first.
    pub fn meet_at(&mut self, number: u64, meeting: &Meeting, cx: &mut Context<Self>) -> bool {
        let target = JoinTarget::Meeting {
            meeting: meeting.id.as_str().into(),
            call: meeting.call.as_ref().map(|call| call.as_str().into()),
            claim: None,
        };
        let here = self.now.as_ref().is_some_and(|(own, view)| {
            let call = view.call.as_ref().map(|call| call.id.0.as_str());
            *own == number && call.is_some() && call == meeting.call.as_ref().map(Id::as_str)
        });
        if self.is_busy() && !here {
            self.asks = Some(Asks {
                number,
                target,
                title: meeting.title.clone().into(),
            });
            cx.notify();
            return false;
        }
        // The page of the calls says why, if this app can't.
        let _ = self.join(number, target, cx);
        true
    }

    /// The answer to [`Asks`].
    pub fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some(asks) = self.asks.take().filter(|_| yes) {
            let _ = self.join(asks.number, asks.target, cx);
        }
        cx.notify();
    }

    /// Whoever calls right before the app ends finds nobody here. Another device rings on.
    pub fn rings(&self) -> &[Ring] {
        if self.held { &[] } else { &self.rings }
    }

    pub fn hold(&mut self, held: bool, cx: &mut Context<Self>) {
        self.held = held;
        cx.notify();
    }

    /// What there is to show about calls with this account.
    fn of(&self, number: u64) -> Option<&CallView> {
        let (own, view) = self.now.as_ref()?;
        (*own == number).then_some(view)
    }

    /// Whether someone is in a call, or comes into one.
    pub fn is_busy(&self) -> bool {
        self.view().is_some_and(|view| view.phase != Phase::Idle)
    }

    fn send(&self, number: u64, command: Command, cx: &mut Context<Self>) -> Result<(), Unsent> {
        self.people
            .update(cx, |people, _| people.call(number, command))
    }

    /// The same for the present call. Nothing happens if it has just ended.
    fn tell(&self, command: Command, cx: &mut Context<Self>) {
        if let Some((number, _)) = &self.now {
            let _ = self.send(*number, command, cx);
        }
    }

    /// Joins, and leaves another call first. Ask before that.
    pub fn join(
        &mut self,
        number: u64,
        target: JoinTarget,
        cx: &mut Context<Self>,
    ) -> Result<(), Unsent> {
        if self.held {
            // A door can open just now. The windows show nothing of this.
            return Err(Unsent::NoEngine);
        }
        let joined = self
            .people
            .update(cx, |people, _| people.switch_call(number, target));
        self.look_for_rings(cx);
        cx.notify();
        joined
    }

    pub fn decline(&mut self, ring: &Ring, cx: &mut Context<Self>) {
        let (number, call) = (ring.number, ring.call.clone());
        self.people.update(cx, |people, cx| {
            people.follow_calls(cx, |calls, accounts, now| {
                calls.decline(number, &call, accounts, now)
            });
        });
        if let Some(alerts) = self.alerts.clone() {
            alerts.update(cx, |alerts, cx| alerts.declined(number, &ring.call, cx));
        }
    }

    /// Something that the engine has no part in, such as muting someone else.
    fn change<C: Change>(&mut self, number: u64, command: &C, cx: &mut Context<Self>) {
        self.refused = None;
        self.people.update(cx, |people, cx| {
            people.follow_calls(cx, |calls, accounts, now| {
                calls.change(number, command, accounts, now)
            });
        });
    }

    fn settings<'a>(&self, cx: &'a App) -> &'a Settings {
        self.people.read(cx).calls().settings()
    }

    fn apply(&mut self, settings: Settings, cx: &mut Context<Self>) {
        self.people
            .update(cx, |people, _| people.calls_mut().set_settings(settings));
        cx.notify();
    }

    /// Reads what someone has chosen here. If nobody has, 1.x can have hidden their room, so
    /// the camera asks first until that is known.
    fn load(&mut self, cx: &mut Context<Self>) {
        let kept = match self.file.as_ref().map(fs::read_to_string) {
            Some(Ok(kept)) => Some(Settings::from_json(&kept)),
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
                record(Level::Warning, "calls", format!("settings: {error}"));
                Some(Settings::unreadable())
            }
            _ => None,
        };
        self.is_chosen = kept.is_some();
        self.apply(kept.unwrap_or_else(Settings::unreadable), cx);
        self.take_past(cx);
    }

    /// Goes on with what someone chose in 1.x, unless they have chosen something here. 1.x's
    /// choices are offered again at each start until ours are on the disk.
    fn take_past(&mut self, cx: &mut Context<Self>) {
        let Some(past) = self.people.read(cx).past() else {
            return;
        };
        let left = past.voice().map(Settings::from_1x_voice);
        self.past = None;
        let is_kept = if self.is_chosen {
            self.file.as_ref().is_some_and(|file| file.exists())
        } else {
            let is_kept = left.as_ref().is_some_and(|left| self.keep(left));
            self.apply(left.unwrap_or_default(), cx);
            is_kept
        };
        if is_kept {
            self.people
                .update(cx, |people, _| people.past_chosen(Part::Voice));
        }
    }

    /// Changes the settings for calls, and keeps them on this computer.
    fn set(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let mut settings = self.settings(cx).clone();
        change(&mut settings);
        self.is_chosen = true;
        if let Some(file) = self.file.clone() {
            let settings = settings.clone();
            disk::write("calls", cx, move || {
                save(&file, &settings);
            });
        }
        self.apply(settings, cx);
    }

    /// Whether they are on the disk now.
    fn keep(&self, settings: &Settings) -> bool {
        self.file.as_ref().is_some_and(|file| save(file, settings))
    }

    /// What a poor connection has done to their camera, until they undo it or have read it.
    fn reduced(&self) -> Option<&'static str> {
        let view = self.view()?;
        words::reduced(view).filter(|_| self.accepted != Some(view.reduction))
    }

    fn accept_reduction(&mut self, cx: &mut Context<Self>) {
        self.accepted = self.view().map(|view| view.reduction);
        cx.notify();
    }

    fn volume(&self, user: &UserId) -> f32 {
        self.volumes.get(user).copied().unwrap_or(1.)
    }

    fn set_volume(&mut self, user: UserId, volume: f32, cx: &mut Context<Self>) {
        let volume = volume.clamp(0., 2.);
        self.volumes.insert(user.clone(), volume);
        self.tell(Command::Volume(user, volume), cx);
        cx.notify();
    }

    fn is_noticing(&self, tab: EntityId) -> bool {
        self.noticing.contains(&tab)
    }

    /// Whether the notice about the transcript is on the screen in this tab.
    fn notice(&mut self, tab: EntityId, shown: bool, cx: &mut Context<Self>) {
        let changed = if shown {
            self.noticing.insert(tab)
        } else {
            self.noticing.remove(&tab)
        };
        if changed {
            self.follow_notice(cx);
            cx.notify();
        }
    }

    fn follow_notice(&mut self, cx: &mut Context<Self>) {
        let about = self.view().and_then(|view| view.transcription.as_ref());
        let Some(about) = about else {
            self.noticing.clear();
            return;
        };
        let shown = !self.noticing.is_empty();
        let changes = match about.notice {
            // Another transcript can begin while the same words stand there.
            TranscriptNotice::Missing => shown,
            TranscriptNotice::Showing => !shown,
            TranscriptNotice::Stood => false,
        };
        if changes {
            let transcript = about.transcript.clone();
            self.tell(Command::NoticeShown(transcript, shown), cx);
        }
    }

    /// Why nobody hears this person, if no tab says it.
    fn unheard(&self) -> Option<&'static str> {
        let view = self.view().filter(|_| self.noticing.is_empty())?;
        words::unheard(view)
    }

    /// What someone wants of the call, with a key or in the bar, a menu or the tray.
    pub fn asked(&self, request: CallRequest, cx: &mut Context<Self>) {
        self.tell(
            match request {
                CallRequest::Mute(muted) => Command::Mute(muted),
                CallRequest::Deafen(deafened) => Command::Deafen(deafened),
                CallRequest::Talk(talking) => Command::Talk(talking),
                CallRequest::Leave => Command::Leave,
            },
            cx,
        );
    }

    /// Leaves the call because the app ends, and gives the server a moment to hear of it.
    /// Nothing if there is no call.
    pub fn leave_for_good(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        if !self.is_busy() {
            return None;
        }
        self.tell(Command::Leave, cx);
        Some(cx.spawn(async move |this, cx| {
            // Usually after the first look. Without an answer, the server notices by itself.
            for _ in 0..20 {
                let pause = Duration::from_millis(50);
                cx.background_executor().timer(pause).await;
                if !matches!(this.read_with(cx, |this, _| this.is_busy()), Ok(true)) {
                    break;
                }
            }
            // What was handed to the network goes out.
            let pause = Duration::from_millis(100);
            cx.background_executor().timer(pause).await;
        }))
    }
}

pub fn home() -> Option<Route> {
    Route::home("calls").ok()
}

/// The page for the call of a channel or conversation.
pub fn route_to(channel: &Id) -> Option<Route> {
    Route::object("calls", "channel", channel.as_str()).ok()
}

/// What a call is called: its channel or conversation.
fn place(account: &Account, channel: Option<&Id>) -> SharedString {
    let channel = channel.and_then(|id| account.lists.channel(id));
    channel.map_or("Meeting".into(), |channel| {
        account.lists.title(channel).into()
    })
}

fn elapsed(account: &Account, started: u64) -> Duration {
    let now = account.server_time(aulora_account::now().ticks);
    let since = now.map_or(0, |now| now - i64::try_from(started).unwrap_or(now));
    Duration::from_millis(u64::try_from(since).unwrap_or(0))
}

/// A guest's name is what they typed.
fn name(account: &Account, row: &Participant) -> String {
    match (&row.guest, Id::new(row.user.0.as_str())) {
        (Some(typed), _) => format!("{typed} (guest)"),
        (None, Some(user)) => account.lists.called(&user).to_owned(),
        (None, None) => "…".into(),
    }
}

pub struct CallsFeature(pub Entity<People>, pub Entity<Calling>);

impl Feature for CallsFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "calls",
            name: "Calls",
            glyph: "wave",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Calls".into()),
            Some("channel") => Some("Call".into()),
            Some(_) => None,
        }
    }
    /// The ID is that of a channel, which the server made. Nobody is in the call because of it.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let channel = route.id().filter(|_| route.kind() == Some("channel"));
        let channel = channel.and_then(Id::new);
        let (people, calling) = (self.0.clone(), self.1.clone());
        Rc::new(CallsScreen(
            cx.new(|cx| CallsView::new(people, calling, host, channel, cx)),
        ))
    }
}

struct CallsScreen(Entity<CallsView>);
impl Screen for CallsScreen {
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
