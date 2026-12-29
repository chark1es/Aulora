//! Before a call: how someone looks and sounds, with which devices, and the way in. Nothing
//! is opened before they ask for it.
use super::{page::CallsView, place};
use aulora_account::Account;
use aulora_api::{Id, calls::Call};
use aulora_calls::words;
use aulora_media::{
    audio::device::Device,
    control::{CallKind, JoinTarget},
    engine::{CallView, Command, Problem, TileKey},
    settings::{BackgroundEffect, Settings},
};
use aulora_ui_gpui::kit::{self, Kind, Row};
use gpui::{
    AnyElement, Context, ObjectFit, SharedString, Stateful, div, img, prelude::*, relative,
};
use std::time::Duration;

/// How often the meter moves.
const METER: Duration = Duration::from_millis(100);

/// What someone wants to join, and with what.
pub struct Before {
    target: JoinTarget,
    channel: Option<Id>,
    /// They wanted to see themselves here. Whether the camera is open says
    /// [`CallView::previews`], since it can fail.
    camera: bool,
    /// They come in with it, or without. If they said nothing here, their settings count.
    seen: Option<bool>,
    /// They want to see that the microphone works.
    microphone: bool,
}

impl Before {
    pub fn of_call(call: &Call) -> Self {
        Self {
            target: JoinTarget::Call(call.id.as_str().into()),
            channel: call.channel.clone(),
            camera: false,
            seen: None,
            microphone: false,
        }
    }

    pub fn of_channel(channel: &Id) -> Self {
        Self {
            target: JoinTarget::Channel {
                channel: channel.as_str().into(),
                kind: CallKind::Voice,
                ring: None,
            },
            channel: Some(channel.clone()),
            camera: false,
            seen: None,
            microphone: false,
        }
    }

    pub fn has_camera(&self) -> bool {
        self.camera
    }

    pub fn is_checking(&self) -> bool {
        self.camera || self.microphone
    }

    /// Whether they come in with their camera on. `as_set` is what their settings say. Not if it
    /// has just failed here.
    fn is_seen(&self, view: Option<&CallView>, as_set: bool) -> bool {
        let fails = |view: &CallView| {
            asks_about_background(view)
                || self.camera && !view.previews && view.problems.iter().any(closes_camera)
        };
        !view.is_some_and(fails) && self.seen.unwrap_or(as_set)
    }

    fn reaches(&self, call: &Call) -> bool {
        match &self.target {
            JoinTarget::Call(id) => id.0 == call.id.as_str(),
            JoinTarget::Channel { .. } => self.channel.is_some() && call.channel == self.channel,
            // Its own page has the way in.
            JoinTarget::Meeting { .. } => false,
        }
    }
}

/// Whether the camera waits for the person's answer about their background.
fn asks_about_background(view: &CallView) -> bool {
    view.problems.contains(&Problem::BackgroundUnavailable)
}

/// Whether the camera is closed because of this.
fn closes_camera(problem: &Problem) -> bool {
    matches!(
        problem,
        Problem::Camera(_) | Problem::BackgroundUnavailable | Problem::BackgroundTooSlow
    )
}

/// Devices of one kind, and how to change the one in the settings.
struct Kindred<'a> {
    key: &'static str,
    title: &'static str,
    devices: &'a [Device],
    chosen: Option<&'a String>,
    set: fn(&mut Settings, Option<String>),
}

impl CallsView {
    /// Closes what was only opened to look and listen.
    pub(super) fn end_checks(&mut self, cx: &mut Context<Self>) {
        self.meter = None;
        if let Some(before) = &mut self.before
            && (std::mem::take(&mut before.camera) | std::mem::take(&mut before.microphone))
        {
            self.command(Command::TestMicrophone(false), cx);
            self.command(Command::TestCamera(false), cx);
        }
    }

    fn check_microphone(&mut self, on: bool, cx: &mut Context<Self>) {
        let on = self.command(Command::TestMicrophone(on), cx) && on;
        if let Some(before) = &mut self.before {
            before.microphone = on;
        }
        self.run_meter(on, cx);
    }

    /// Draws the meter again and again while it is on the screen.
    pub(super) fn run_meter(&mut self, on: bool, cx: &mut Context<Self>) {
        self.meter = on.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(METER).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            })
        });
        cx.notify();
    }

    fn check_camera(&mut self, on: bool, cx: &mut Context<Self>) {
        let on = self.command(Command::TestCamera(on), cx) && on;
        if let Some(before) = &mut self.before {
            before.camera = on;
            before.seen = Some(on);
        }
        cx.notify();
    }

    /// They hid their background, which this version can't do. Nobody sees their room before
    /// they have agreed to that, once.
    pub(super) fn background_question(
        &self,
        view: &CallView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !asks_about_background(view) {
            return None;
        }
        let colors = self.host.colors(cx);
        let words = words::problem(&Problem::BackgroundUnavailable);
        let in_call = view.call.is_some();
        let yes = "Turn on the camera anyway";
        let yes = self.act(
            "background.yes",
            yes,
            Kind::Other,
            cx,
            move |this, _, cx| {
                this.calling.update(cx, |calling, cx| {
                    calling.set(|settings| settings.background_shown = true, cx);
                });
                this.command(Command::Dismiss, cx);
                if in_call {
                    this.command(Command::Camera(true), cx);
                } else {
                    this.check_camera(true, cx);
                }
            },
        );
        let no = self.act(
            "background.no",
            "Leave it off",
            Kind::Main,
            cx,
            |this, _, cx| {
                this.command(Command::Dismiss, cx);
                if let Some(before) = &mut this.before {
                    before.camera = false;
                    before.seen = Some(false);
                }
            },
        );
        let question = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(kit::status(colors, self.id("background"), words, true))
            .child(div().flex().flex_wrap().gap_2().child(no).child(yes));
        Some(question.into_any_element())
    }

    /// Everybody sees their room, and nobody has told them yet that this can be changed. Said
    /// once, in one line.
    pub(super) fn background_offer(
        &self,
        view: &CallView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let settings = self.calling.read(cx).settings(cx);
        let shows_room = view.media.camera && settings.background_effect == BackgroundEffect::None;
        if !shows_room || settings.background_offered {
            return None;
        }
        let colors = self.host.colors(cx);
        let words = "Others see your room. Under “Devices” you can put something behind you.";
        let read = self.act("offer.read", "Dismiss", Kind::Other, cx, |this, _, cx| {
            this.calling.update(cx, |calling, cx| {
                calling.set(|settings| settings.background_offered = true, cx);
            });
        });
        let offer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(kit::status(colors, self.id("offer"), words, false))
            .child(read);
        Some(offer.into_any_element())
    }

    fn enter(&mut self, cx: &mut Context<Self>) {
        let Some(before) = &self.before else { return };
        let calling = self.calling.read(cx);
        let camera = before.is_seen(calling.view(), calling.settings(cx).join_with_camera);
        let target = before.target.clone();
        let listens = before.microphone;
        let busy = self.calling.read(cx).is_busy();
        let Some(number) = self.account(cx).map(|account| account.number) else {
            return;
        };
        self.meter = None;
        if listens {
            self.command(Command::TestMicrophone(false), cx);
        }
        let joined = self
            .calling
            .update(cx, |calling, cx| calling.join(number, target, cx));
        match joined {
            Ok(()) => {
                self.unsent = None;
                // During another call that would be what the others there get.
                if !busy {
                    self.command(Command::Camera(camera), cx);
                }
                // The way back in, once the call is over.
                self.before = self.channel.as_ref().map(Before::of_channel);
            }
            Err(why) => self.unsent = Some(words::unsent(why).into()),
        }
        cx.notify();
    }

    /// The page with the way into a call.
    pub(super) fn entrance(
        &self,
        before: &Before,
        account: &Account,
        view: Option<&CallView>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let calls = self.people.read(cx).calls();
        let live = calls.of(account.number).into_iter();
        let call = live
            .flat_map(|calls| calls.live())
            .find(|it| before.reaches(it));
        let place = place(account, before.channel.as_ref());
        let who = call.filter(|call| !call.participants.is_empty()).map_or(
            "Nobody is in the call.".to_owned(),
            |call| {
                let who = call.participants.iter().map(|row| match &row.guest {
                    Some(typed) => typed.clone(),
                    None => account.lists.called(&row.user).to_owned(),
                });
                format!("In the call: {}", who.collect::<Vec<_>>().join(", "))
            },
        );
        let transcribed = call.is_some_and(|call| call.transcript.is_some());
        let transcribed = transcribed.then(|| {
            kit::status(
                colors,
                self.id("before.transcript"),
                words::TRANSCRIBED,
                false,
            )
        });
        let settings = self.calling.read(cx).settings(cx);
        let muted = settings.join_muted;
        let as_set = settings.join_with_camera;
        let busy = self.calling.read(cx).is_busy();
        let microphone = self.toggle(
            "before.mute",
            "Come in muted",
            muted,
            cx,
            move |this, _, cx| {
                this.calling.update(cx, |calling, cx| {
                    calling.set(|settings| settings.join_muted = !muted, cx);
                });
            },
        );
        // During another call the camera and the microphone are what the others there get.
        let camera = !busy && view.is_some_and(|view| view.previews);
        let seen = before.is_seen(view, as_set);
        let checks = (!busy).then(|| {
            let listens = before.microphone;
            let words = "Check the microphone";
            let check = self.toggle("before.check", words, listens, cx, move |this, _, cx| {
                this.check_microphone(!listens, cx);
            });
            let films = self.toggle("before.camera", "Camera", seen, cx, move |this, _, cx| {
                this.check_camera(!seen, cx);
            });
            // Nothing opens a camera by itself, not even their own choice.
            let looks = (seen && !camera).then(|| {
                self.act(
                    "before.look",
                    "Show me my picture",
                    Kind::Other,
                    cx,
                    |this, _, cx| this.check_camera(true, cx),
                )
            });
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(films)
                .children(looks)
                .child(check)
        });
        let unseen = (!busy && seen && !camera).then(|| {
            let words = "Your camera goes on when you join.";
            kit::note(colors, self.id("before.seen"), words)
        });
        let preview = camera.then(|| {
            let picture = self.pictures.read(cx).get(&TileKey::OwnCamera);
            let picture = picture.map(|picture| {
                img(picture)
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
            });
            let id = self.id("before.preview");
            div()
                .id(id.clone())
                .accessibility_id(id)
                .role(gpui::Role::Image)
                .aria_label("Your camera, which nobody else sees yet")
                .relative()
                .w_full()
                .h(kit::space(48))
                .overflow_hidden()
                .rounded(kit::space(2))
                .bg(kit::color(colors.surface_2))
                .children(picture)
                .child(self.measured(TileKey::OwnCamera, cx))
        });
        let meter = before.microphone.then(|| self.level(cx));
        let question = view.and_then(|view| self.background_question(view, cx));
        let problems = view.into_iter().flat_map(|view| &view.problems);
        let problems = problems.filter(|one| **one != Problem::BackgroundUnavailable);
        let problems = problems.enumerate().map(|(at, problem)| {
            let id = self.id(&format!("before.problem.{at}"));
            kit::status(colors, id, words::problem(problem), true).into_any_element()
        });
        let devices = view
            .filter(|_| !busy && (before.camera || before.microphone))
            .map(|view| self.devices(view, cx));
        let join = match (busy, call.is_some()) {
            (true, _) => "Leave and join",
            (false, true) => "Join",
            (false, false) => "Call",
        };
        let switch = busy.then(|| kit::note(colors, self.id("before.switch"), words::SWITCH));
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                self.act("before.join", join, Kind::Main, cx, |this, _, cx| {
                    this.enter(cx)
                }),
            )
            .children(self.channel.is_none().then(|| {
                self.act("before.back", "Back", Kind::Other, cx, |this, _, cx| {
                    this.end_checks(cx);
                    this.before = None;
                    cx.notify();
                })
            }));
        let mut all = vec![
            kit::title(self.id("before.title"), format!("Call in {place}")).into_any_element(),
            kit::note(colors, self.id("before.who"), who).into_any_element(),
        ];
        all.extend(transcribed.map(IntoElement::into_any_element));
        let looks = preview.is_some();
        all.extend(preview.map(IntoElement::into_any_element));
        if looks {
            all.extend(self.backgrounds(cx));
        }
        all.push(microphone.into_any_element());
        all.extend(checks.map(IntoElement::into_any_element));
        all.extend(unseen.map(IntoElement::into_any_element));
        all.extend(meter);
        all.extend(question);
        all.extend(problems);
        all.extend(devices.into_iter().flatten());
        all.extend(switch.map(IntoElement::into_any_element));
        all.push(buttons.into_any_element());
        let words = "More about sound and camera";
        let tunes = self.tunes;
        let more = self
            .act("before.more", words, Kind::Quiet, cx, |this, _, cx| {
                this.tunes = !this.tunes;
                cx.notify();
            })
            .aria_expanded(tunes);
        all.push(div().flex().child(more).into_any_element());
        if tunes {
            all.extend(self.tuning(!looks, cx));
        }
        all
    }

    /// The microphone's level, as a bar. It isn't read out, because it would never be quiet.
    pub(super) fn level(&self, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let engine = self.people.read(cx).calls().engine();
        let level = engine.map_or(0., |engine| engine.microphone_level());
        div()
            .w_full()
            .h(kit::space(2))
            .rounded_full()
            .overflow_hidden()
            .bg(kit::color(colors.surface_3))
            .child(
                div()
                    .h_full()
                    .w(relative(level.clamp(0., 1.)))
                    .bg(kit::color(colors.secondary)),
            )
            .into_any_element()
    }

    /// Which microphone, speakers and camera.
    pub(super) fn devices(&self, view: &CallView, cx: &Context<Self>) -> Vec<AnyElement> {
        let settings = self.calling.read(cx).settings(cx);
        let kinds = [
            Kindred {
                key: "microphone",
                title: "Microphone",
                devices: &view.devices.inputs,
                chosen: settings.input_device_id.as_ref(),
                set: |settings, id| settings.input_device_id = id,
            },
            Kindred {
                key: "speakers",
                title: "Speakers",
                devices: &view.devices.outputs,
                chosen: settings.output_device_id.as_ref(),
                set: |settings, id| settings.output_device_id = id,
            },
            Kindred {
                key: "camera",
                title: "Camera",
                devices: &view.cameras,
                chosen: settings.camera_device_id.as_ref(),
                set: |settings, id| settings.camera_device_id = id,
            },
        ];
        let some = kinds.iter().filter(|kind| !kind.devices.is_empty());
        some.map(|kind| self.choose(kind, cx)).collect()
    }

    fn choose(&self, kind: &Kindred<'_>, cx: &Context<Self>) -> AnyElement {
        let (colors, set) = (self.host.colors(cx), kind.set);
        let option = |at: usize, id: Option<String>, name: &str, chosen: bool| {
            let own = self.id(&format!("device.{}.{at}", kind.key));
            let look = Row {
                chosen,
                ..Row::default()
            };
            let name = SharedString::from(name.to_owned());
            kit::row(colors, own, name.clone(), name, look).on_click(cx.listener(
                move |this, _, _, cx| {
                    let id = id.clone();
                    this.calling
                        .update(cx, |calling, cx| calling.set(|all| set(all, id), cx));
                },
            ))
        };
        // One that isn't connected now stays chosen, and the system's is used meanwhile.
        let here = |device: &Device| kind.chosen == Some(&device.id);
        let usual = !kind.devices.iter().any(here);
        let id = self.id(&format!("devices.{}", kind.key));
        let rows = kind.devices.iter().enumerate().map(|(at, device)| {
            option(at + 1, Some(device.id.clone()), &device.name, here(device))
        });
        self.group(&format!("devices.{}.group", kind.key), kind.title)
            .flex()
            .flex_col()
            .w_full()
            .child(kit::section(id, kind.title))
            .child(option(0, None, "As the system says", usual))
            .children(rows)
            .into_any_element()
    }

    /// Something that is on or off.
    pub(super) fn toggle(
        &self,
        name: &str,
        words: &'static str,
        on: bool,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut gpui::Window, &mut Context<Self>) + 'static,
    ) -> Stateful<gpui::Div> {
        let colors = self.host.colors(cx);
        self.act(name, words, Kind::Other, cx, act)
            .aria_toggled(on.into())
            .when(on, |x| {
                x.bg(kit::color(colors.surface_3))
                    .border_color(kit::color(colors.secondary))
            })
    }
}
