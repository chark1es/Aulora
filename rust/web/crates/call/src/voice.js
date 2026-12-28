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
