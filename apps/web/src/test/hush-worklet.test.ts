import { afterEach, describe, expect, it, vi } from "vitest";
import {
  Decimator,
  designLowpass,
  HOP,
  HushChain,
  Interpolator,
  PREFILL,
  RATIO,
} from "../lib/voice/hush-worklet";

const RATE = 48_000;

function tone(freq: number, length: number, amplitude = 0.5): Float32Array {
  return Float32Array.from(
    { length },
    (_, i) => amplitude * Math.sin((2 * Math.PI * freq * i) / RATE),
  );
}

/** Runs a signal through the chain in 128-sample render quanta. */
function run(chain: HushChain, input: Float32Array): Float32Array {
  const output = new Float32Array(input.length);
  for (let i = 0; i < input.length; i += 128) {
    const n = Math.min(128, input.length - i);
    chain.process(input.subarray(i, i + n), n, output.subarray(i, i + n));
  }
  return output;
}

const identity = (input: Float32Array, output: Float32Array) => {
  output.set(input);
  return true;
};

/** Amplitude of `freq` in `signal[from..to)` by projecting on a sine and a cosine. */
function amplitudeAt(signal: Float32Array, freq: number, delay: number, from: number, to: number) {
  let re = 0;
  let im = 0;
  for (let i = from; i < to; i++) {
    const t = (2 * Math.PI * freq * (i - delay)) / RATE;
    const v = signal[i] ?? 0;
    re += v * Math.sin(t);
    im += v * Math.cos(t);
  }
  return (2 * Math.hypot(re, im)) / (to - from);
}

describe("designLowpass", () => {
  it("is symmetric with unity gain at DC", () => {
    const h = designLowpass();
    expect(h.reduce((a, b) => a + b, 0)).toBeCloseTo(1, 5);
    for (let i = 0; i < h.length; i++) {
      expect(h[i]).toBeCloseTo(h.at(-1 - i) ?? Number.NaN, 6);
    }
  });
});

describe("resampling", () => {
  it("decimates by three and interpolates back to three times the samples", () => {
    const down = new Float32Array(200);
    expect(new Decimator().process(new Float32Array(300), 300, down)).toBe(100);
    const up = new Float32Array(600);
    expect(new Interpolator().process(new Float32Array(200), 200, up)).toBe(600);
  });

  it("keeps the phase across blocks that are not a multiple of three", () => {
    const x = tone(440, 1000);
    const whole = new Float32Array(400);
    const a = new Decimator().process(x, 1000, whole);
    const parts = new Decimator();
    const out = new Float32Array(400);
    let produced = 0;
    for (let i = 0; i < 1000; i += 128) {
      const n = Math.min(128, 1000 - i);
      produced += parts.process(x.subarray(i, i + n), n, out.subarray(produced));
    }
    expect(produced).toBe(a);
    for (let i = 0; i < a; i++) {
      expect(out[i]).toBeCloseTo(whole[i] ?? Number.NaN, 6);
    }
  });

  it.each([100, 440, 1000, 3000, 5000, 6000])(
    "passes %i Hz through the round trip without changing its level",
    (freq) => {
      const out = run(new HushChain(identity), tone(freq, 24_000));
      const delay = 733;
      const gain = amplitudeAt(out, freq, delay, 8000, 20_000) / 0.5;
      expect(20 * Math.log10(gain)).toBeGreaterThan(-0.1);
      expect(20 * Math.log10(gain)).toBeLessThan(0.1);
    },
  );

  it.each([9000, 12_000, 20_000])("removes %i Hz, which the model cannot represent", (freq) => {
    const out = run(new HushChain(identity), tone(freq, 24_000));
    const peak = out.slice(8000).reduce((m, v) => Math.max(m, Math.abs(v)), 0);
    expect(peak).toBeLessThan(0.001);
  });

  it("delays by the prefill plus the two filters, a fixed few tens of samples past one hop", () => {
    const impulse = new Float32Array(4800);
    impulse[1000] = 1;
    const out = run(new HushChain(identity), impulse);
    let peak = 0;
    for (let i = 0; i < out.length; i++) {
      if (Math.abs(out[i] ?? 0) > Math.abs(out[peak] ?? 0)) {
        peak = i;
      }
    }
    const delay = peak - 1000;
    expect(delay).toBeGreaterThanOrEqual(PREFILL);
    expect(delay).toBeLessThan(PREFILL + 120);
  });
});

describe("HushChain", () => {
  it("never underruns once running, whatever the block size", () => {
    const chain = new HushChain(identity);
    const input = tone(300, 48_000);
    const out = new Float32Array(input.length);
    let i = 0;
    for (const size of [128, 128, 64, 128, 100, 128]) {
      for (; i + size <= input.length && i < 4000; i += size) {
        chain.process(input.subarray(i, i + size), size, out.subarray(i, i + size));
      }
    }
    expect(chain.underruns).toBe(0);
  });

  it("feeds the model whole hops and writes its output, not the input", () => {
    const seen: number[] = [];
    const chain = new HushChain((input, output) => {
      seen.push(input.length);
      output.fill(0.25);
      return true;
    });
    const out = run(chain, new Float32Array(9600));
    expect(seen.every((n) => n === HOP)).toBe(true);
    expect(seen.length).toBeGreaterThanOrEqual(9600 / RATIO / HOP - 1);
    expect(out.slice(-1000).every((v) => Math.abs(v - 0.25) < 0.01)).toBe(true);
  });

  it("goes silent rather than pass the raw voice on when the model fails", () => {
    let calls = 0;
    const chain = new HushChain((_input, output) => {
      calls += 1;
      output.fill(0.5);
      return calls < 3;
    });
    const out = run(chain, tone(500, 9600));
    expect(chain.failed).toBe(true);
    expect(out.slice(-2000).every((v) => v === 0)).toBe(true);
  });
});

describe("the worklet processor", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  async function processor() {
    let Registered: (new () => Record<string, unknown>) | null = null;
    vi.stubGlobal(
      "AudioWorkletProcessor",
      class {
        port = { onmessage: null, postMessage: vi.fn() };
      },
    );
    vi.stubGlobal("registerProcessor", (_name: string, ctor: new () => Record<string, unknown>) => {
      Registered = ctor;
    });
    vi.resetModules();
    await import("../lib/voice/hush-worklet");
    return new (
      Registered as unknown as new () => {
        port: { postMessage: ReturnType<typeof vi.fn> };
        chain: unknown;
        alive: boolean;
        process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
      }
    )();
  }

  it("reports a model call that throws, then stops and outputs silence", async () => {
    const node = await processor();
    node.chain = {
      failed: false,
      process: (_input: Float32Array, _count: number, out: Float32Array) => {
        out.fill(0.7);
        throw new Error("unreachable");
      },
    };
    const output = new Float32Array(128);
    const keepGoing = node.process([[new Float32Array(128)]], [[output]]);
    expect(keepGoing).toBe(true);
    expect(output.every((v) => v === 0)).toBe(true);
    expect(node.port.postMessage).toHaveBeenCalledWith({
      type: "error",
      message: "unreachable",
    });
    expect(node.alive).toBe(false);
    // The next quantum ends the node instead of running a destroyed model.
    expect(node.process([[new Float32Array(128)]], [[output]])).toBe(false);
  });
});
