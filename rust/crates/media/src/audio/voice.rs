//! The thread that carries sound between the devices and the call.
//!
//! Device callbacks only move samples through fixed buffers. This thread does
//! the work, so a slow window or a busy network never reaches the callbacks,
//! and audio doesn't depend on rendering.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use rtrb::{Consumer, Producer};
use tokio::sync::mpsc::UnboundedSender;

use super::{
    AudioSink, FRAME, MicPipeline, Mixer, RATE, Resampler, VoiceProcessor,
    device::{AudioHost, DeviceError, DeviceList, OpenStream, input_buffer, output_buffer, pick},
    isolation::IsolationProvider,
    to_f32,
};
use crate::settings::{Settings, Suppression};

const STEP: Duration = Duration::from_millis(5);
const POLL_DEVICES: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(1);
const INPUT_BUFFER: usize = 48_000;
const OUTPUT_BUFFER: usize = 48_000;
/// Playback starts with this much queued and adds more if a device takes larger
/// bites than that.
const QUEUE_MS: usize = 30;
const MAX_QUEUE_MS: usize = 150;

/// The mix for the speakers, 10 ms of stereo at a time.
pub trait Playback: Send + Sync {
    fn pull(&self, out: &mut [i16; FRAME * 2]) -> bool;
}

impl<K: Clone + Eq + std::hash::Hash + Send> Playback for Mixer<K> {
    fn pull(&self, out: &mut [i16; FRAME * 2]) -> bool {
        Mixer::pull(self, out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VoiceEvent {
    Devices(DeviceList),
    Speaking(bool),
    /// The level that really runs, which can be less than what was asked for.
    Suppression(Suppression),
    Input(Result<(), DeviceError>),
    Output(Result<(), DeviceError>),
}

pub struct VoiceOptions {
    pub host: Arc<dyn AudioHost>,
    pub playback: Arc<dyn Playback>,
    pub processor: Box<dyn VoiceProcessor>,
    pub isolation: Box<dyn IsolationProvider>,
    pub settings: Settings,
    pub events: UnboundedSender<VoiceEvent>,
}

enum Command {
    Settings(Box<Settings>),
    Sink(Option<Arc<dyn AudioSink>>),
    Tap(Option<Arc<dyn AudioSink>>),
    Transmit(bool),
    Devices(DeviceList),
    Stop,
}

/// Owns the open devices. Dropping it closes them.
pub struct Voice {
    commands: mpsc::Sender<Command>,
    level: Arc<AtomicU32>,
}

impl Voice {
    pub fn start(options: VoiceOptions) -> std::io::Result<Self> {
        let (commands, inbox) = mpsc::channel();
        let level = Arc::new(AtomicU32::new(0));
        let host = Arc::clone(&options.host);
        let shown = Arc::clone(&level);
        thread::Builder::new()
            .name("aulora-voice".into())
            .spawn(move || {
                // Here, because a new noise suppressor may have to warm up. No
                // device is open yet.
                let mut core = Core::new(options, shown);
                loop {
                    loop {
                        match inbox.try_recv() {
                            Err(mpsc::TryRecvError::Empty) => break,
                            Ok(Command::Stop) | Err(_) => return,
                            Ok(command) => core.command(command),
                        }
                    }
                    core.step();
                    thread::sleep(STEP);
                }
            })?;
        // Listing devices can take long enough to be heard, so it has a thread
        // of its own. It ends once the voice thread does.
        let devices = commands.clone();
        let alive = Arc::downgrade(&level);
        thread::Builder::new()
            .name("aulora-audio-devices".into())
            .spawn(move || {
                super::suppress::prepare();
                let mut known = None;
                while alive.strong_count() > 0 {
                    let list = host.devices();
                    if known.as_ref() != Some(&list) {
                        known = Some(list.clone());
                        if devices.send(Command::Devices(list)).is_err() {
                            return;
                        }
                    }
                    thread::sleep(POLL_DEVICES);
                }
            })?;
        Ok(Self { commands, level })
    }

    pub fn apply(&self, settings: &Settings) {
        self.send(Command::Settings(Box::new(settings.clone())));
    }

    /// Where the microphone goes, or nowhere.
    pub fn send_to(&self, sink: Option<Arc<dyn AudioSink>>) {
        self.send(Command::Sink(sink));
    }

    /// Who else gets exactly what the call gets, or nobody.
    pub fn tap(&self, sink: Option<Arc<dyn AudioSink>>) {
        self.send(Command::Tap(sink));
    }

    /// Off while muted, or while the push-to-talk key is up.
    pub fn transmit(&self, on: bool) {
        self.send(Command::Transmit(on));
    }

    /// The microphone's level, 0 to 1, also while muted.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        // Releases the microphone at once, not when the device list ends.
        self.send(Command::Stop);
    }
}

struct Input {
    device: String,
    stream: OpenStream,
    samples: Consumer<f32>,
    resampler: Resampler,
    pending: Vec<f32>,
}

struct Output {
    device: String,
    stream: OpenStream,
    feed: Producer<f32>,
    resampler: Resampler,
    queue_ms: usize,
    primed: bool,
}

struct Core {
    host: Arc<dyn AudioHost>,
    playback: Arc<dyn Playback>,
    pipeline: MicPipeline,
    settings: Settings,
    /// `None` until the devices have been listed once.
    devices: Option<DeviceList>,
    input: Option<Input>,
    output: Option<Output>,
    retry_input: Option<Instant>,
    retry_output: Option<Instant>,
    sink: Option<Arc<dyn AudioSink>>,
    tap: Option<Arc<dyn AudioSink>>,
    transmit: bool,
    speaking: bool,
    suppression: Option<Suppression>,
    level: Arc<AtomicU32>,
    events: UnboundedSender<VoiceEvent>,
    raw: Vec<f32>,
}

impl Core {
    fn new(options: VoiceOptions, level: Arc<AtomicU32>) -> Self {
        let mut core = Self {
            host: options.host,
            playback: options.playback,
            pipeline: MicPipeline::new(options.processor, options.isolation),
            settings: options.settings,
            devices: None,
            input: None,
            output: None,
            retry_input: None,
            retry_output: None,
            sink: None,
            tap: None,
            transmit: false,
            speaking: false,
            suppression: None,
            level,
            events: options.events,
            raw: Vec::new(),
        };
        core.apply();
        core
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Settings(settings) => {
                self.settings = *settings;
                self.apply();
                self.retry_now();
            }
            Command::Sink(sink) => self.sink = sink,
            Command::Tap(sink) => self.tap = sink,
            Command::Transmit(on) => self.transmit = on,
            Command::Devices(list) => {
                self.devices = Some(list.clone());
                self.retry_now();
                self.tell(VoiceEvent::Devices(list));
            }
            Command::Stop => {}
        }
    }

    fn apply(&mut self) {
        let running = self.pipeline.apply(&self.settings);
        if self.suppression != Some(running) {
            self.suppression = Some(running);
            self.tell(VoiceEvent::Suppression(running));
        }
    }

    fn retry_now(&mut self) {
        self.retry_input = None;
        self.retry_output = None;
    }

    fn tell(&self, event: VoiceEvent) {
        let _ = self.events.send(event);
    }

    fn step(&mut self) {
        self.follow_devices();
        self.capture();
        self.play();
    }

    /// Opens, moves or closes streams so that they match the choice and what is
    /// plugged in.
    fn follow_devices(&mut self) {
        let Some(devices) = &self.devices else {
            return;
        };
        let now = Instant::now();
        let chosen = self.settings.input_device_id.as_deref();
        let wanted = pick(chosen, &devices.inputs, devices.default_input.as_deref());
        let fits = |open: &Input| Some(open.device.as_str()) == wanted && !open.stream.broken.get();
        if !self.input.as_ref().is_some_and(fits)
            && self.retry_input.is_none_or(|at| now >= at)
            && (wanted.is_some() || self.input.is_some() || self.retry_input.is_none())
        {
            // Closed first: many devices open only once.
            self.input = None;
            self.retry_input = Some(now + RETRY);
            let opened = open_input(&*self.host, wanted, chosen);
            let _ = self.events.send(VoiceEvent::Input(
                opened.as_ref().map(|_| ()).map_err(Clone::clone),
            ));
            self.input = opened.ok();
            if self.input.is_none() {
                self.level.store(0, Ordering::Relaxed);
            }
        }
        let chosen = self.settings.output_device_id.as_deref();
        let wanted = pick(chosen, &devices.outputs, devices.default_output.as_deref());
        let fits =
            |open: &Output| Some(open.device.as_str()) == wanted && !open.stream.broken.get();
        if !self.output.as_ref().is_some_and(fits)
            && self.retry_output.is_none_or(|at| now >= at)
            && (wanted.is_some() || self.output.is_some() || self.retry_output.is_none())
        {
            self.output = None;
            self.retry_output = Some(now + RETRY);
            let opened = open_output(&*self.host, wanted, chosen);
            let _ = self.events.send(VoiceEvent::Output(
                opened.as_ref().map(|_| ()).map_err(Clone::clone),
            ));
            self.output = opened.ok();
        }
    }

    fn capture(&mut self) {
        let Some(input) = &mut self.input else {
            if std::mem::take(&mut self.speaking) {
                self.tell(VoiceEvent::Speaking(false));
            }
            return;
        };
        self.raw.clear();
        while let Ok(sample) = input.samples.pop() {
            self.raw.push(sample);
        }
        input.resampler.process(&self.raw, &mut input.pending);
        // After a stall, what was said a moment ago matters more than all of it.
        let late = input.pending.len().saturating_sub(FRAME * 20);
        input.pending.drain(..late);
        let whole = input.pending.len() / FRAME * FRAME;
        let mut speaking = self.speaking;
        for chunk in input.pending[..whole].as_chunks::<FRAME>().0 {
            let mut frame = [0_i16; FRAME];
            for (sample, raw) in frame.iter_mut().zip(chunk) {
                *sample = super::to_i16(*raw);
            }
            let processed = self.pipeline.capture(&mut frame);
            self.level
                .store(processed.level.to_bits(), Ordering::Relaxed);
            speaking = processed.speaking && self.transmit;
            if !self.transmit {
                frame.fill(0);
            }
            for sink in self.sink.iter().chain(&self.tap) {
                sink.push(&frame);
            }
        }
        input.pending.drain(..whole);
        if speaking != self.speaking {
            self.speaking = speaking;
            self.tell(VoiceEvent::Speaking(speaking));
        }
    }

    fn play(&mut self) {
        let Some(output) = &mut self.output else {
            return;
        };
        let per_ms = output.stream.rate as usize * 2 / 1_000;
        let queued = OUTPUT_BUFFER - output.feed.slots();
        if queued == 0 && output.primed && output.queue_ms < MAX_QUEUE_MS {
            output.queue_ms += 10;
        }
        let mut missing = (output.queue_ms * per_ms)
            .min(OUTPUT_BUFFER / 2)
            .saturating_sub(queued);
        while missing > 0 {
            let mut frame = [0_i16; FRAME * 2];
            self.playback.pull(&mut frame);
            self.pipeline.playback(&mut frame);
            self.raw.clear();
            let samples = frame.map(to_f32);
            output.resampler.process(&samples, &mut self.raw);
            for sample in &self.raw {
                let _ = output.feed.push(*sample);
            }
            missing = missing.saturating_sub(self.raw.len().max(1));
        }
        output.primed = true;
    }
}

fn open_input(
    host: &dyn AudioHost,
    wanted: Option<&str>,
    chosen: Option<&str>,
) -> Result<Input, DeviceError> {
    let device = wanted.ok_or(DeviceError::Missing)?;
    let (sink, samples) = input_buffer(INPUT_BUFFER);
    // Asking for "the default" lets the system move the stream by itself.
    let stream = host.open_input(chosen.filter(|id| *id == device), sink)?;
    Ok(Input {
        device: device.into(),
        resampler: Resampler::new(stream.rate, RATE, 1),
        stream,
        samples,
        pending: Vec::new(),
    })
}

fn open_output(
    host: &dyn AudioHost,
    wanted: Option<&str>,
    chosen: Option<&str>,
) -> Result<Output, DeviceError> {
    let device = wanted.ok_or(DeviceError::Missing)?;
    let (feed, source) = output_buffer(OUTPUT_BUFFER);
    let stream = host.open_output(chosen.filter(|id| *id == device), source)?;
    Ok(Output {
        device: device.into(),
        resampler: Resampler::new(RATE, stream.rate, 2),
        stream,
        feed,
        queue_ms: QUEUE_MS,
        primed: false,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;
    use crate::audio::{
        Unprocessed,
        device::{Broken, Device, InputSink, OutputSource},
        isolation::Disabled,
    };

    #[derive(Default)]
    struct Host {
        inputs: Mutex<Vec<(Option<String>, InputSink, Broken)>>,
        outputs: Mutex<Vec<(Option<String>, OutputSource, Broken)>>,
        refuse: Mutex<Option<DeviceError>>,
    }

    impl AudioHost for Host {
        fn devices(&self) -> DeviceList {
            DeviceList::default()
        }
        fn open_input(&self, id: Option<&str>, sink: InputSink) -> Result<OpenStream, DeviceError> {
            if let Some(error) = self.refuse.lock().unwrap().clone() {
                return Err(error);
            }
            let broken = Broken::default();
            let row = (id.map(Into::into), sink, broken.clone());
            self.inputs.lock().unwrap().push(row);
            Ok(OpenStream {
                rate: 48_000,
                broken,
                keep: Box::new(()),
            })
        }
        fn open_output(
            &self,
            id: Option<&str>,
            source: OutputSource,
        ) -> Result<OpenStream, DeviceError> {
            let broken = Broken::default();
            let row = (id.map(Into::into), source, broken.clone());
            self.outputs.lock().unwrap().push(row);
            Ok(OpenStream {
                rate: 48_000,
                broken,
                keep: Box::new(()),
            })
        }
    }

    #[derive(Default)]
    struct Sent(Mutex<Vec<i16>>);
    impl AudioSink for Sent {
        fn push(&self, frame: &[i16]) {
            self.0.lock().unwrap().push(frame[0]);
        }
    }

    struct Rig {
        core: Core,
        host: Arc<Host>,
        mixer: Arc<Mixer<u8>>,
        sent: Arc<Sent>,
        events: UnboundedReceiver<VoiceEvent>,
    }

    fn rig() -> Rig {
        let host = Arc::new(Host::default());
        let mixer = Arc::new(Mixer::default());
        let sent = Arc::new(Sent::default());
        let (tell, events) = unbounded_channel();
        let mut settings = Settings {
            noise_gate_threshold: 0.0,
            ..Settings::default()
        };
        settings.set_suppression(Suppression::Off);
        let mut core = Core::new(
            VoiceOptions {
                host: host.clone(),
                playback: mixer.clone(),
                processor: Box::new(Unprocessed),
                isolation: Box::new(Disabled),
                settings,
                events: tell,
            },
            Arc::default(),
        );
        core.command(Command::Sink(Some(sent.clone())));
        Rig {
            core,
            host,
            mixer,
            sent,
            events,
        }
    }

    fn list(inputs: &[&str]) -> Command {
        let devices = |ids: &[&str]| -> Vec<Device> {
            ids.iter()
                .map(|id| Device {
                    id: (*id).into(),
                    name: (*id).into(),
                })
                .collect()
        };
        Command::Devices(DeviceList {
            inputs: devices(inputs),
            outputs: devices(&["speakers"]),
            default_input: inputs.first().map(|id| (*id).into()),
            default_output: Some("speakers".into()),
        })
    }

    fn opened(host: &Host) -> Vec<Option<String>> {
        let inputs = host.inputs.lock().unwrap();
        inputs.iter().map(|(id, ..)| id.clone()).collect()
    }

    #[test]
    fn a_muted_microphone_sends_silence_but_still_shows_its_level() {
        let mut rig = rig();
        let tapped = Arc::new(Sent::default());
        rig.core.command(Command::Tap(Some(tapped.clone())));
        rig.core.command(list(&["mic"]));
        rig.core.step();
        for transmit in [false, true] {
            rig.core.command(Command::Transmit(transmit));
            rig.host.inputs.lock().unwrap()[0].1.write(&[0.5; FRAME], 1);
            rig.core.step();
        }
        let sent = rig.sent.0.lock().unwrap().clone();
        assert_eq!(*tapped.0.lock().unwrap(), sent, "the tap gets the same");
        assert_eq!(sent[0], 0);
        assert!((i32::from(sent[1]) - 16_383).abs() < 4, "{sent:?}");
        assert!(f32::from_bits(rig.core.level.load(Ordering::Relaxed)) > 0.9);
        let mut spoke = 0;
        while let Ok(event) = rig.events.try_recv() {
            spoke += usize::from(event == VoiceEvent::Speaking(true));
        }
        assert_eq!(spoke, 1, "only while it transmits");
    }

    #[test]
    fn a_chosen_headset_is_followed_out_and_back() {
        let mut rig = rig();
        let mut settings = rig.core.settings.clone();
        settings.input_device_id = Some("headset".into());
        rig.core.command(Command::Settings(Box::new(settings)));
        for inputs in [
            &["built-in", "headset"][..],
            &["built-in"],
            &["built-in", "headset"],
        ] {
            rig.core.command(list(inputs));
            rig.core.step();
            rig.core.step();
        }
        let headset = Some("headset".to_owned());
        assert_eq!(opened(&rig.host), [headset.clone(), None, headset]);
        assert_eq!(
            rig.host.outputs.lock().unwrap().len(),
            1,
            "speakers stay open"
        );
    }

    #[test]
    fn a_broken_stream_is_reopened_but_not_in_a_tight_loop() {
        let mut rig = rig();
        rig.core.command(list(&["mic"]));
        rig.core.step();
        rig.host.inputs.lock().unwrap()[0].2.set();
        rig.core.step();
        assert_eq!(opened(&rig.host).len(), 1, "waits a second");
        rig.core.retry_input = Some(Instant::now());
        rig.core.step();
        assert_eq!(opened(&rig.host).len(), 2);
    }

    #[test]
    fn a_refused_microphone_is_reported_and_playback_goes_on() {
        let mut rig = rig();
        *rig.host.refuse.lock().unwrap() = Some(DeviceError::Denied);
        rig.core.command(list(&["mic"]));
        rig.mixer.push(&1, &[8_192; FRAME * 2 * 4]);
        rig.core.step();
        let mut events = vec![];
        while let Ok(event) = rig.events.try_recv() {
            events.push(event);
        }
        assert!(events.contains(&VoiceEvent::Input(Err(DeviceError::Denied))));
        assert!(events.contains(&VoiceEvent::Output(Ok(()))));
        let mut played = [0.0; 8];
        rig.host.outputs.lock().unwrap()[0].1.fill(&mut played, 2);
        assert!((played[0] - 0.25).abs() < 0.01, "{played:?}");
    }

    #[test]
    fn a_device_that_takes_large_bites_gets_a_longer_queue() {
        let mut rig = rig();
        rig.core.command(list(&["mic"]));
        rig.core.step();
        let mut bite = vec![0.0; 4_800 * 2];
        for _ in 0..20 {
            rig.host.outputs.lock().unwrap()[0].1.fill(&mut bite, 2);
            rig.core.step();
        }
        let output = rig.core.output.as_ref().unwrap();
        assert!(output.queue_ms >= 100, "{}", output.queue_ms);
        assert!(output.queue_ms <= MAX_QUEUE_MS);
    }
}
