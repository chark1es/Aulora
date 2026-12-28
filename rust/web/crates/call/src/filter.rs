//! What a member does to their own voice before it is sent: its level, a gate, and a
//! network that takes noise away. The arithmetic is in `voice.js`, beside the page.
use crate::{
    js,
    sending::Shaper,
    voice::{named, only},
};
use aulora_client_calls::devices::Filter;
use js_sys::{Array, ArrayBuffer, Promise};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::{
    AnalyserNode, AudioContext, AudioContextOptions, AudioContextState, AudioWorkletNode,
    AudioWorkletNodeOptions, MediaStream, MediaStreamAudioSourceNode, MediaStreamConstraints,
    MediaStreamTrack, Response,
};

/// Looks at a context that starts, and how long to wait between two looks.
const LOOKS: u32 = 20;
const LOOK: i32 = 50;

pub async fn rest(milliseconds: i32) {
    let waits = Promise::new(&mut |done, _| {
        if let Some(window) = web_sys::window() {
            let _ =
                window.set_timeout_with_callback_and_timeout_and_arguments_0(&done, milliseconds);
        }
    });
    let _ = JsFuture::from(waits).await;
}

/// Without a sound output some browsers never begin, and what never begins is silent.
async fn begins(context: &AudioContext) -> bool {
    let _ = context.resume();
    for _ in 0..LOOKS {
        if context.state() == AudioContextState::Running {
            return true;
        }
        rest(LOOK).await;
    }
    false
}

fn values(filter: Filter) -> JsValue {
    let (gain, open) = (filter.gain.into(), filter.open.into());
    js::object(&[("gain", gain), ("open", open)]).into()
}

/// The network was made for this many samples in a second, and knows nothing else.
const RATE: f32 = 48_000.0;
/// How long its file may take, in milliseconds. Nobody is heard before.
const PATIENCE: i32 = 10_000;

/// The network, or nothing if it can't be had here. Ask before the microphone is opened:
/// only then may the browser's own suppression be off.
pub async fn network() -> Option<ArrayBuffer> {
    let address = named("quiet")?;
    let asked = web_sys::window()?.fetch_with_str(&address);
    let late = future_to_promise(async {
        rest(PATIENCE).await;
        Ok(JsValue::UNDEFINED)
    });
    let answer = JsFuture::from(Promise::race(&Array::of2(&asked, &late))).await;
    let answer: Response = answer.ok()?.dyn_into().ok()?;
    if !answer.ok() {
        return None;
    }
    let bytes = JsFuture::from(answer.array_buffer().ok()?).await.ok()?;
    // Whether this browser can run it. Beside the page nobody hears of an error.
    let runs = js_sys::WebAssembly::validate(&bytes).unwrap_or(false);
    runs.then(|| bytes.unchecked_into())
}

struct Shaped {
    context: AudioContext,
    raw: MediaStreamTrack,
    node: AudioWorkletNode,
    /// It does everything that was asked for.
    is_whole: bool,
    /// A browser may throw away what nobody holds.
    _source: MediaStreamAudioSourceNode,
    _stalls: Closure<dyn FnMut()>,
}

impl Shaper for Shaped {
    fn source(&self) -> &MediaStreamTrack {
        &self.raw
    }

    fn is_whole(&self) -> bool {
        self.is_whole
    }

    fn set(&self, filter: Filter) {
        if let Ok(port) = self.node.port() {
            let _ = port.post_message(&values(filter));
        }
    }
}

impl Drop for Shaped {
    fn drop(&mut self) {
        self.context.set_onstatechange(None);
        self.raw.stop();
        let _ = self.context.close();
    }
}

async fn build(
    context: &AudioContext,
    raw: &MediaStreamTrack,
    filter: Filter,
    network: Option<&ArrayBuffer>,
) -> Result<
    (
        MediaStreamAudioSourceNode,
        AudioWorkletNode,
        MediaStreamTrack,
    ),
    JsValue,
> {
    let module = named("voice").ok_or(JsValue::UNDEFINED)?;
    JsFuture::from(context.audio_worklet()?.add_module(&module)?).await?;
    if !begins(context).await {
        return Err(JsValue::UNDEFINED);
    }
    let stream = MediaStream::new_with_tracks(&Array::of1(raw))?;
    let source = context.create_media_stream_source(&stream)?;
    let options = AudioWorkletNodeOptions::new();
    let given = values(filter);
    if let Some(network) = network {
        js::set(&given, "network", network);
    }
    js::set(&options, "processorOptions", &given);
    js::set(
        &options,
        "outputChannelCount",
        &Array::of1(&JsValue::from(1)),
    );
    let node = AudioWorkletNode::new_with_options(context, "filter", &options)?;
    let end = context.create_media_stream_destination()?;
    source.connect_with_audio_node(&node)?;
    node.connect_with_audio_node(&end)?;
    let made = only(&end.stream()).ok_or(JsValue::UNDEFINED)?;
    Ok((source, node, made))
}

/// The track to send in place of this one. `None` if this browser can't do it: a voice
/// that is too loud is better than none.
pub async fn shape(
    raw: &MediaStreamTrack,
    filter: Filter,
    network: Option<&ArrayBuffer>,
) -> Option<(MediaStreamTrack, Box<dyn Shaper>)> {
    let context = if network.is_some() {
        let options = AudioContextOptions::new();
        options.set_sample_rate(RATE);
        AudioContext::new_with_context_options(&options).ok()?
    } else {
        AudioContext::new().ok()?
    };
    let Ok((source, node, made)) = build(&context, raw, filter, network).await else {
        let _ = context.close();
        return None;
    };
    // A phone call or another program can stop it, and nobody would be heard.
    let again = context.clone();
    let stalls = Closure::<dyn FnMut()>::new(move || {
        if !matches!(
            again.state(),
            AudioContextState::Running | AudioContextState::Closed
        ) {
            let _ = again.resume();
        }
    });
    context.set_onstatechange(Some(stalls.as_ref().unchecked_ref()));
    let shaped = Shaped {
        context,
        // `raw.clone()` would be the browser's own: a second track, while the first goes on
        // recording and nobody can stop it any more.
        raw: Clone::clone(raw),
        node,
        is_whole: network.is_some() || !filter.network,
        _source: source,
        _stalls: stalls,
    };
    Some((made, Box::new(shaped)))
}

/// Listens to a microphone without sending it, to show how loud it is.
pub struct Meter {
    context: AudioContext,
    track: MediaStreamTrack,
    looks: AnalyserNode,
    _source: MediaStreamAudioSourceNode,
}

impl Meter {
    /// Takes what a browser takes as `audio`.
    pub async fn open(constraints: &JsValue) -> Result<Self, JsValue> {
        let options = MediaStreamConstraints::new();
        options.set_audio(constraints);
        let track = crate::call::opened(&options).await?;
        let listens = || -> Result<_, JsValue> {
            let context = AudioContext::new()?;
            let _ = context.resume();
            let looks = context.create_analyser()?;
            let stream = MediaStream::new_with_tracks(&Array::of1(&track))?;
            let source = context.create_media_stream_source(&stream)?;
            source.connect_with_audio_node(&looks)?;
            Ok((context, looks, source))
        };
        match listens() {
            Ok((context, looks, source)) => Ok(Self {
                context,
                track,
                looks,
                _source: source,
            }),
            Err(error) => {
                track.stop();
                Err(error)
            }
        }
    }

    /// The highest wave of just now, from 0 to 1, as the gate sees it.
    #[must_use]
    pub fn loudest(&self) -> f64 {
        let mut waves = [0.0_f32; 2048];
        self.looks.get_float_time_domain_data(&mut waves);
        let loudest = waves.iter().fold(0.0_f32, |most, one| most.max(one.abs()));
        f64::from(loudest)
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.track.stop();
        let _ = self.context.close();
    }
}
