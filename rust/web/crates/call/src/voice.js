// Takes the microphone as the call gets it, and gives 100 ms at a time as the
// transcriber reads it: 16 kHz, mono, 16 bits, the lower byte first. It runs beside
// the page, so it goes on while the page is hidden. Until the page says `true`, it
// throws everything away.
const RATE = 16_000;
const SAMPLES = RATE / 10;
const NOTHING = 1e-9;

registerProcessor(
  "voice",
  class extends AudioWorkletProcessor {
    constructor() {
      super();
      this.on = false;
      this.forget();
      this.port.onmessage = ({ data }) => {
        this.on = data === true;
        this.forget();
      };
    }

    forget() {
      this.frame = new DataView(new ArrayBuffer(SAMPLES * 2));
      this.count = 0;
      this.sum = 0;
      this.covered = 0;
    }

    process([channels]) {
      if (!this.on || !channels?.length) return true;
      // One of ours is the mean of what it covers. What lies on a border counts for
      // both sides, by its share.
      const covers = sampleRate / RATE;
      for (let at = 0; at < channels[0].length; at++) {
        let sample = 0;
        for (const channel of channels) sample += channel[at] / channels.length;
        for (let left = 1; left > NOTHING; ) {
          const share = Math.min(left, covers - this.covered);
          this.sum += sample * share;
          this.covered += share;
          left -= share;
          if (covers - this.covered < NOTHING) {
            this.put(this.sum / covers);
            this.sum = 0;
            this.covered = 0;
          }
        }
      }
      return true;
    }

    put(sample) {
      const loud = Math.max(-1, Math.min(1, sample));
      this.frame.setInt16(this.count * 2, Math.round(loud * (loud < 0 ? 0x8000 : 0x7fff)), true);
      this.count += 1;
      if (this.count < SAMPLES) return;
      const { buffer } = this.frame;
      this.port.postMessage(buffer, [buffer]);
      this.frame = new DataView(new ArrayBuffer(SAMPLES * 2));
      this.count = 0;
    }
  },
);

// Makes a microphone louder or quieter, and sends nothing while it hears less than
// `open`, the height of a wave from 0 to 1. At 0 it always sends.
const HOLD = 0.25;
const OPENS = 0.005;
const CLOSES = 0.05;

/** RNNoise, from `crates/quiet`. What goes in comes out clean 480 samples later. */
class Quiet {
  constructor(bytes) {
    // Here it may take its time: nothing is heard yet.
    const { exports } = new WebAssembly.Instance(new WebAssembly.Module(bytes));
    this.clean = exports.quiet_clean;
    this.memory = exports.memory;
    this.place = exports.quiet_frame();
    this.heard = new Float32Array(480);
    this.made = new Float32Array(480);
    this.at = 0;
  }

  /** Where it reads and writes. Its memory can grow in every call, and whatever looked into it
   * before looks at nothing then. */
  get frame() {
    if (this.seen?.buffer !== this.memory.buffer) {
      this.seen = new Float32Array(this.memory.buffer, this.place, this.heard.length);
    }
    return this.seen;
  }

  run(sound) {
    for (let at = 0; at < sound.length; at++) {
      this.heard[this.at] = sound[at];
      sound[at] = this.made[this.at];
      this.at += 1;
      if (this.at === this.heard.length) {
        this.frame.set(this.heard);
        this.clean();
        this.made.set(this.frame);
        this.at = 0;
        // What isn't a number stays so for ever.
        if (Number.isNaN(this.made[0])) throw new Error("the network is lost");
      }
    }
  }
}

registerProcessor(
  "filter",
  class extends AudioWorkletProcessor {
    constructor({ processorOptions }) {
      super();
      this.set(processorOptions);
      this.quiet = null;
      try {
        if (processorOptions.network) this.quiet = new Quiet(processorOptions.network);
      } catch {
        // The page hears of it below.
      }
      this.factor = 0;
      this.left = 0;
      this.port.onmessage = ({ data }) => this.set(data);
      this.tell();
    }

    /** That it runs, and whether with the network. A browser goes on with one that has failed,
     * and plays nothing, so the page waits for this. */
    tell() {
      this.port.postMessage({ network: Boolean(this.quiet) });
    }

    set({ gain, open }) {
      this.gain = gain;
      this.open = open;
    }

    /** Whether this much is sent. It closes later and lower than it opens, or it would flutter. */
    lets(loudest, length) {
      if (loudest >= this.open || (this.left > 0 && loudest >= this.open / 2)) {
        this.left = HOLD * sampleRate;
      } else {
        this.left -= length;
      }
      return this.left > 0;
    }

    process([channels], [[out]]) {
      if (!channels?.length || !out) return true;
      for (let at = 0; at < out.length; at++) {
        let sample = 0;
        for (const channel of channels) sample += channel[at] / channels.length;
        out[at] = sample;
      }
      // Before the gate, which then closes on what is left of the noise.
      try {
        this.quiet?.run(out);
      } catch {
        // Better with its noise than not heard.
        this.quiet = null;
        this.tell();
      }
      let loudest = 0;
      for (const sample of out) loudest = Math.max(loudest, Math.abs(sample));
      const wanted = this.lets(loudest, out.length) ? this.gain : 0;
      const step = Math.max(this.gain, 1) / ((wanted > this.factor ? OPENS : CLOSES) * sampleRate);
      for (let at = 0; at < out.length; at++) {
        this.factor += Math.max(-step, Math.min(step, wanted - this.factor));
        out[at] = Math.max(-1, Math.min(1, out[at] * this.factor));
      }
      return true;
    }
  },
);
