// AudioWorklet that runs the Hush speech-enhancement model (DeepFilterNet3 at
// 16 kHz) through the vendored `deepfilter.wasm`. It is loaded as a real file by
// `audioWorklet.addModule`, so it is plain ES with no imports and must not use
// APIs that an AudioWorkletGlobalScope lacks (`fetch`, `TextDecoder`, timers).
//
// The AudioContext stays at the microphone's 48 kHz. Inside, the signal is
// decimated to 16 kHz, enhanced in 160-sample hops, and interpolated back:
//
//   48 kHz in -> low-pass + decimate by 3 -> 160-sample hops -> wasm model
//             -> zero-stuff by 3 + low-pass -> FIFO -> 48 kHz out
//
// The resampler classes are exported so they can be unit tested.

export const HOST_RATE = 48_000;
export const MODEL_RATE = 16_000;
export const RATIO = 3;
/** Samples per model hop at 16 kHz (10 ms). */
export const HOP = 160;
/** Output samples held back at start so a slow frame cannot cause an underrun. */
export const PREFILL = 640;
const FIFO_SIZE = 8192;

const FILTER_TAPS = 96;
const FILTER_CUTOFF_HZ = 7200;
const FILTER_KAISER_BETA = 7.5;

function besselI0(x) {
  let sum = 1;
  let term = 1;
  for (let k = 1; k < 40; k++) {
    term *= (x / (2 * k)) ** 2;
    sum += term;
  }
  return sum;
}

/** Kaiser-windowed sinc low-pass with unity gain at DC, for the 48 kHz rate. */
export function designLowpass(
  taps = FILTER_TAPS,
  cutoffHz = FILTER_CUTOFF_HZ,
  sampleRate = HOST_RATE,
  beta = FILTER_KAISER_BETA,
) {
  const h = new Float32Array(taps);
  const fc = cutoffHz / sampleRate;
  const mid = (taps - 1) / 2;
  const norm = besselI0(beta);
  let sum = 0;
  for (let n = 0; n < taps; n++) {
    const x = n - mid;
    const sinc = x === 0 ? 2 * fc : Math.sin(2 * Math.PI * fc * x) / (Math.PI * x);
    const r = x / mid;
    const window = besselI0(beta * Math.sqrt(Math.max(0, 1 - r * r))) / norm;
    h[n] = sinc * window;
    sum += h[n];
  }
  for (let n = 0; n < taps; n++) {
    h[n] /= sum;
  }
  return h;
}

/** 48 kHz to 16 kHz: low-pass, then keep every third sample. Streaming. */
export class Decimator {
  constructor(taps = designLowpass()) {
    this.taps = taps;
    this.size = 128;
    this.mask = this.size - 1;
    this.history = new Float32Array(this.size);
    this.pos = 0;
    this.phase = 0;
  }

  /** Consumes `count` samples and writes the 16 kHz samples to `out`; returns how many. */
  process(input, count, out) {
    const { taps, history, mask } = this;
    const n = taps.length;
    let produced = 0;
    for (let i = 0; i < count; i++) {
      history[this.pos] = input[i];
      this.pos = (this.pos + 1) & mask;
      this.phase += 1;
      if (this.phase === RATIO) {
        this.phase = 0;
        let acc = 0;
        let idx = (this.pos - 1) & mask;
        for (let k = 0; k < n; k++) {
          acc += taps[k] * history[idx];
          idx = (idx - 1) & mask;
        }
        out[produced++] = acc;
      }
    }
    return produced;
  }
}

/** 16 kHz to 48 kHz: polyphase interpolation by three. Streaming. */
export class Interpolator {
  constructor(taps = designLowpass()) {
    // One polyphase branch per output phase; gain RATIO restores the level
    // lost to zero stuffing.
    this.branches = [];
    for (let p = 0; p < RATIO; p++) {
      const branch = [];
      for (let k = p; k < taps.length; k += RATIO) {
        branch.push(taps[k] * RATIO);
      }
      this.branches.push(Float32Array.from(branch));
    }
    this.size = 64;
    this.mask = this.size - 1;
    this.history = new Float32Array(this.size);
    this.pos = 0;
  }

  /** Consumes `count` 16 kHz samples and writes `count * 3` samples to `out`. */
  process(input, count, out) {
    const { branches, history, mask } = this;
    let produced = 0;
    for (let i = 0; i < count; i++) {
      history[this.pos] = input[i];
      this.pos = (this.pos + 1) & mask;
      for (let p = 0; p < RATIO; p++) {
        const branch = branches[p];
        let acc = 0;
        let idx = (this.pos - 1) & mask;
        for (let k = 0; k < branch.length; k++) {
          acc += branch[k] * history[idx];
          idx = (idx - 1) & mask;
        }
        out[produced++] = acc;
      }
    }
    return produced;
  }
}

/** Thin wrapper over the raw exports of `deepfilter.wasm` (see scripts/deepfilter-wasm). */
export class DeepFilter {
  constructor(instance, model, attenuationLimitDb) {
    const x = instance.exports;
    this.x = x;
    const modelPtr = x.df_alloc(model.byteLength);
    new Uint8Array(x.memory.buffer, modelPtr, model.byteLength).set(model);
    this.state = x.df_create(modelPtr, model.byteLength, attenuationLimitDb);
    x.df_dealloc(modelPtr, model.byteLength);
    if (this.state === 0) {
      throw new Error(`model rejected: ${this.lastError()}`);
    }
    this.frame = x.df_frame_length(this.state);
    this.sampleRate = x.df_sample_rate(this.state);
    // The buffers live inside the wasm state, so they are initialised, aligned
    // and stay put for as long as the state does.
    this.inPtr = x.df_input_ptr(this.state);
    this.outPtr = x.df_output_ptr(this.state);
  }

  lastError() {
    const { memory, df_error_ptr, df_error_len } = this.x;
    const bytes = new Uint8Array(memory.buffer, df_error_ptr(), df_error_len());
    let text = "";
    for (const byte of bytes) {
      text += String.fromCharCode(byte);
    }
    return text;
  }

  /** Enhances one `frame`-sample hop into `output`. Returns false on failure. */
  process(input, output) {
    const { x, frame } = this;
    // `memory.buffer` is replaced when the heap grows, so view it afresh.
    new Float32Array(x.memory.buffer, this.inPtr, frame).set(input);
    const snr = x.df_process(this.state);
    if (Number.isNaN(snr)) {
      return false;
    }
    output.set(new Float32Array(x.memory.buffer, this.outPtr, frame));
    return true;
  }

  free() {
    if (this.state !== 0) {
      this.x.df_free(this.state);
      this.state = 0;
    }
  }
}

/**
 * The resample -> enhance -> resample chain with a fixed-latency output FIFO,
 * independent of the AudioWorklet so it can be tested with a fake model.
 */
export class HushChain {
  /** `enhance(input160, output160)` returns false on failure. */
  constructor(enhance) {
    this.enhance = enhance;
    this.decimator = new Decimator();
    this.interpolator = new Interpolator();
    this.down = new Float32Array(128);
    this.inFrame = new Float32Array(HOP);
    this.inFill = 0;
    this.outFrame = new Float32Array(HOP);
    this.up = new Float32Array(HOP * RATIO);
    this.fifo = new Float32Array(FIFO_SIZE);
    this.read = 0;
    // Start with silence queued so the first frame has time to be computed.
    this.write = PREFILL;
    this.underruns = 0;
    this.failed = false;
  }

  /** Processes one block of any length; `output` must be at least `count` long. */
  process(input, count, output) {
    let offset = 0;
    while (offset < count) {
      // The decimator yields at most ceil(chunk / 3) samples; chunk of 128 fits `down`.
      const chunk = Math.min(128, count - offset);
      const produced = this.decimator.process(
        input.subarray(offset, offset + chunk),
        chunk,
        this.down,
      );
      for (let i = 0; i < produced; i++) {
        this.inFrame[this.inFill++] = this.down[i];
        if (this.inFill === HOP) {
          this.inFill = 0;
          this.runFrame();
        }
      }
      offset += chunk;
    }
    for (let i = 0; i < count; i++) {
      if (this.read === this.write) {
        output[i] = 0;
        this.underruns += 1;
      } else {
        output[i] = this.fifo[this.read % FIFO_SIZE];
        this.read += 1;
      }
    }
  }

  runFrame() {
    let ok = !this.failed;
    if (ok) {
      ok = this.enhance(this.inFrame, this.outFrame);
    }
    if (!ok) {
      // Never pass the raw voice on: a failed frame is silence.
      this.failed = true;
      this.outFrame.fill(0);
    }
    this.interpolator.process(this.outFrame, HOP, this.up);
    for (let i = 0; i < this.up.length; i++) {
      this.fifo[this.write % FIFO_SIZE] = this.up[i];
      this.write += 1;
    }
    // The FIFO holds ~10 ms; if the consumer ever stalls, drop the oldest audio.
    if (this.write - this.read > FIFO_SIZE - HOP * RATIO) {
      this.read = this.write - (FIFO_SIZE >> 1);
    }
  }
}

/* global AudioWorkletProcessor, registerProcessor */
if (typeof registerProcessor === "function") {
  class HushProcessor extends AudioWorkletProcessor {
    constructor() {
      super();
      this.filter = null;
      this.chain = null;
      this.alive = true;
      this.silence = new Float32Array(128);
      this.port.onmessage = (event) => {
        const message = event.data;
        if (message?.type === "init") {
          void this.init(message);
        } else if (message?.type === "destroy") {
          this.destroy();
        }
      };
    }

    async init({ wasm, model, attenuationLimitDb }) {
      try {
        // A compiled module when the browser can post one, raw bytes otherwise.
        const instance =
          wasm instanceof WebAssembly.Module
            ? new WebAssembly.Instance(wasm, {})
            : (await WebAssembly.instantiate(wasm, {})).instance;
        // Building the model is slow (about half a second); audio is not routed
        // here until `ready` has been posted.
        const filter = new DeepFilter(instance, new Uint8Array(model), attenuationLimitDb);
        if (filter.frame !== HOP || filter.sampleRate !== MODEL_RATE) {
          const detail = `${filter.frame} samples at ${filter.sampleRate} Hz`;
          filter.free();
          throw new Error(`unsupported model: ${detail}`);
        }
        if (!this.alive) {
          filter.free();
          return;
        }
        this.filter = filter;
        this.chain = new HushChain((input, output) => filter.process(input, output));
        this.port.postMessage({ type: "ready" });
      } catch (error) {
        this.port.postMessage({ type: "error", message: String(error?.message ?? error) });
      }
    }

    destroy() {
      this.alive = false;
      this.chain = null;
      this.filter?.free();
      this.filter = null;
    }

    process(inputs, outputs) {
      if (!this.alive) {
        return false;
      }
      const output = outputs[0]?.[0];
      if (output === undefined) {
        return true;
      }
      if (this.chain === null) {
        output.fill(0);
        return true;
      }
      const input = inputs[0]?.[0] ?? this.silence;
      let failure = null;
      try {
        this.chain.process(input, output.length, output);
        if (this.chain.failed) {
          failure = "the model failed while running";
        }
      } catch (error) {
        // A wasm trap (such as a Rust panic) throws out of the model call.
        failure = String(error?.message ?? error);
      }
      if (failure !== null) {
        this.port.postMessage({ type: "error", message: failure });
        this.destroy();
        // Fail silent rather than send the unprocessed voice.
        output.fill(0);
      }
      return true;
    }
  }
  registerProcessor("aulora-hush", HushProcessor);
}
