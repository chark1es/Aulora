//! The thread that records and plays. It owns both streams, so nothing else can
//! use one after it is released.

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};

use jni::{
    Env, JavaVM,
    errors::{Error, Result},
    objects::JShortArray,
    refs::Global,
    sys::{jint, jshort},
};

use super::{attributes, tidy};
use crate::{
    android::*,
    model::{
        tone::{self, BLOCK, RATE},
        voice::Order,
    },
};

// Values of public constants in the Android SDK.
const VOICE_COMMUNICATION: jint = 7;
const CHANNEL_IN_MONO: jint = 16;
const CHANNEL_OUT_MONO: jint = 4;
const ENCODING_PCM_16BIT: jint = 2;
const STATE_INITIALIZED: jint = 1;
const WRITE_NON_BLOCKING: jint = 1;
const READ_NON_BLOCKING: jint = 1;

const RUN: u8 = 0;
const PAUSE: u8 = 1;
const STOP: u8 = 2;

/// Threads that still have a stream.
static ENGINES: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Shared {
    order: AtomicU8,
    /// Whether it ended for a reason of its own.
    failed: AtomicBool,
    /// Samples that Android took from the output stream, and gave to the input.
    played: AtomicU64,
    recorded: AtomicU64,
    /// The most of the test tone that any block of the recording held, in
    /// thousandths. This is how the tests know that the recording is real.
    tone: AtomicU64,
}

thread_local! {
    /// The last engine's counters, which outlive it.
    static LAST: RefCell<Arc<Shared>> = RefCell::default();
}

pub struct Engine(Arc<Shared>);

impl Engine {
    /// Posts `notice` to `handler` once the thread has ended and released both
    /// streams, whatever the reason.
    pub fn start(env: &mut Env, handler: &Handler, notice: &EngineNotice) -> Result<Self> {
        let handler = env.new_global_ref(handler)?;
        let notice = env.new_global_ref(notice)?;
        let shared = Arc::<Shared>::default();
        LAST.set(shared.clone());
        let engine = Self(shared.clone());
        ENGINES.fetch_add(1, Relaxed);
        let spawned = thread::Builder::new().name("audio".into()).spawn(move || {
            run(&shared, &handler, &notice);
            // While the thread is still attached to the VM.
            drop((handler, notice));
        });
        if spawned.is_err() {
            ENGINES.fetch_sub(1, Relaxed);
            return Err(Error::NullPtr("audio thread"));
        }
        Ok(engine)
    }

    pub fn order(&self, order: Order) {
        let order = match order {
            Order::Run => RUN,
            Order::Pause => PAUSE,
            Order::Stop => STOP,
        };
        self.0.order.store(order, Relaxed);
    }
}

impl Engine {
    /// After its notice: whether it couldn't go on, or was told to stop.
    pub fn failed(&self) -> bool {
        self.0.failed.load(Relaxed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.order(Order::Stop);
    }
}

fn run(
    shared: &Shared,
    handler: &Global<Handler<'static>>,
    notice: &Global<EngineNotice<'static>>,
) {
    let vm = JavaVM::singleton();
    let ran = match &vm {
        Ok(vm) => vm.attach_current_thread(|env| stream(env, shared)),
        Err(_) => Err(Error::UninitializedJavaVM),
    };
    // Both streams are gone by now. The main thread says that audio is off only once
    // it has heard this.
    shared.failed.store(ran.is_err(), Relaxed);
    ENGINES.fetch_sub(1, Relaxed);
    // Without a VM there is no Android to tell either.
    if let Ok(vm) = vm {
        let _ = vm.attach_current_thread(|env| handler.post(env, notice));
    }
}

fn stream(env: &mut Env, shared: &Shared) -> Result<()> {
    let track = output(env)?;
    let result = input(env).and_then(|record| {
        let result = pump(env, shared, &track, &record);
        tidy(env, |env| record.release(env));
        result
    });
    tidy(env, |env| track.release(env));
    result
}

fn output<'local>(env: &mut Env<'local>) -> Result<AudioTrack<'local>> {
    let rate = RATE as jint;
    let format = AudioFormatBuilder::new(env)?
        .set_sample_rate(env, rate)?
        .set_encoding(env, ENCODING_PCM_16BIT)?
        .set_channel_mask(env, CHANNEL_OUT_MONO)?
        .build(env)?;
    let attributes = attributes(env)?;
    let least = AudioTrack::get_min_buffer_size(env, rate, CHANNEL_OUT_MONO, ENCODING_PCM_16BIT)?;
    AudioTrackBuilder::new(env)?
        .set_audio_attributes(env, &attributes)?
        .set_audio_format(env, &format)?
        .set_buffer_size_in_bytes(env, least.max(BLOCK as jint * 4))?
        .build(env)
}

fn input<'local>(env: &mut Env<'local>) -> Result<AudioRecord<'local>> {
    let rate = RATE as jint;
    let least = AudioRecord::get_min_buffer_size(env, rate, CHANNEL_IN_MONO, ENCODING_PCM_16BIT)?;
    let record = AudioRecord::new(
        env,
        VOICE_COMMUNICATION,
        rate,
        CHANNEL_IN_MONO,
        ENCODING_PCM_16BIT,
        least.max(BLOCK as jint * 8),
    )?;
    if record.get_state(env)? == STATE_INITIALIZED {
        return Ok(record);
    }
    tidy(env, |env| record.release(env));
    Err(Error::NullPtr("microphone"))
}

/// Moves up to 20 ms at a time until told to stop. No call here waits for Android, so
/// that an order is followed within a few milliseconds, even if a stream is stuck.
fn pump(env: &mut Env, shared: &Shared, track: &AudioTrack, record: &AudioRecord) -> Result<()> {
    let mut samples = [0; BLOCK];
    tone::fill(&mut samples);
    let playing = JShortArray::new(env, BLOCK)?;
    playing.set_region(env, 0, &samples)?;
    let recording = JShortArray::new(env, BLOCK)?;
    let (mut filled, mut written) = (0, 0);
    let mut running = false;
    loop {
        match shared.order.load(Relaxed) {
            STOP => break,
            PAUSE => {
                if running {
                    track.pause(env)?;
                    record.stop(env)?;
                    running = false;
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }
            _ if !running => {
                record.start_recording(env)?;
                track.play(env)?;
                running = true;
            }
            _ => {}
        }
        let left = (BLOCK - written) as jint;
        let taken = track.write(env, &playing, written as jint, left, WRITE_NON_BLOCKING)?;
        let taken = moved(taken)?;
        written = (written + taken) % BLOCK;
        let head = track.get_playback_head_position(env)?;
        shared.played.store(head.cast_unsigned().into(), Relaxed);
        loop {
            let room = (BLOCK - filled) as jint;
            let count = record.read(env, &recording, filled as jint, room, READ_NON_BLOCKING)?;
            let count = moved(count)?;
            if count == 0 {
                break;
            }
            shared.recorded.fetch_add(count as u64, Relaxed);
            filled += count;
            if filled == BLOCK {
                filled = 0;
                let mut heard: [jshort; BLOCK] = [0; BLOCK];
                recording.get_region(env, 0, &mut heard)?;
                shared.tone.fetch_max(tone::share(&heard).into(), Relaxed);
            }
        }
        if taken == 0 {
            // The track is full, which sets the pace.
            thread::sleep(Duration::from_millis(5));
        }
    }
    if running {
        record.stop(env)?;
        track.stop(env)?;
    }
    Ok(())
}

/// Both streams report errors as negative counts.
fn moved(count: jint) -> Result<usize> {
    usize::try_from(count).map_err(|_| Error::NullPtr("audio stream"))
}

pub fn report() -> [(&'static str, u64); 4] {
    let last = LAST.with_borrow(Arc::clone);
    [
        ("engines", ENGINES.load(Relaxed)),
        ("played", last.played.load(Relaxed)),
        ("recorded", last.recorded.load(Relaxed)),
        ("tone", last.tone.load(Relaxed)),
    ]
}
