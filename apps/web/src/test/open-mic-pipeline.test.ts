import {
  DEFAULT_VOICE_SETTINGS,
  type NoiseSuppressionLevel,
  noiseSuppressionFlags,
} from "@aulora/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const media = vi.hoisted(() => ({ acquireUserMedia: vi.fn() }));
vi.mock("../lib/voice/media", () => media);

const lib = vi.hoisted(() => ({
  failRnnoiseWorklet: false,
  failBinary: false,
  binaryLoad: null as Promise<void> | null,
  binaryAsked: false,
  failGate: false,
  gateLoad: null as Promise<void> | null,
  hushModel: true as boolean,
  hush: "ready" as "ready" | "error" | "hang" | "no-module-clone" | "no-worklet",
  hushMessages: [] as unknown[],
  hushNodes: [] as {
    onprocessorerror: (() => void) | null;
    port: { onmessage: ((event: { data: unknown }) => void) | null };
  }[],
  contextRate: 48_000,
  modelRevision: 0,
  modelLoad: null as Promise<Uint8Array | null> | null,
  modelAsked: false,
  addModuleDelayMs: 0,
  /** The delayed Hush worklet is loading, and its timer is set. */
  hushWorkletLoading: false,
  storage: true,
  reportMissing: vi.fn(),
}));
vi.mock("../lib/voice/hush-model", () => ({
  hushModelRevision: () => lib.modelRevision,
  hushModelStorageAvailable: () => lib.storage,
  reportHushModelMissing: () => lib.reportMissing(),
  loadHushModel: async () => {
    lib.modelAsked = true;
    return lib.modelLoad ?? (lib.hushModel ? new Uint8Array(16) : null);
  },
}));
vi.mock("@sapphi-red/web-noise-suppressor", () => ({
  loadRnnoise: async () => {
    lib.binaryAsked = true;
    if (lib.binaryLoad !== null) {
      await lib.binaryLoad;
    }
    if (lib.failBinary) {
      throw new Error("wasm blocked");
    }
    return new ArrayBuffer(8);
  },
  RnnoiseWorkletNode: class {
    connect = vi.fn();
    disconnect = vi.fn();
    destroy = vi.fn();
  },
  NoiseGateWorkletNode: class {
    connect = vi.fn();
    disconnect = vi.fn();
  },
}));
vi.mock("@sapphi-red/web-noise-suppressor/noiseGateWorklet.js?url", () => ({ default: "gate.js" }));
vi.mock("@sapphi-red/web-noise-suppressor/rnnoiseWorklet.js?url", () => ({ default: "rnn.js" }));
vi.mock("@sapphi-red/web-noise-suppressor/rnnoise.wasm?url", () => ({ default: "a.wasm" }));
vi.mock("@sapphi-red/web-noise-suppressor/rnnoise_simd.wasm?url", () => ({ default: "b.wasm" }));

/** The Hush worklet node: answers the `init` message the way the real worklet would. */
class FakeHushNode {
  constructor() {
    lib.hushNodes.push(this);
  }
  connect = vi.fn();
  disconnect = vi.fn();
  onprocessorerror: (() => void) | null = null;
  port: {
    onmessage: ((event: { data: unknown }) => void) | null;
    postMessage: (message: { type: string; wasm?: unknown }) => void;
    close: () => void;
  } = {
    onmessage: null,
    close: vi.fn(),
    postMessage: (message) => {
      lib.hushMessages.push(message);
      if (message.type !== "init") {
        return;
      }
      if (lib.hush === "no-module-clone" && message.wasm instanceof WebAssembly.Module) {
        throw new DOMException("cannot clone", "DataCloneError");
      }
      if (lib.hush === "error") {
        queueMicrotask(() =>
          this.port.onmessage?.({ data: { type: "error", message: "model rejected" } }),
        );
      } else if (lib.hush !== "hang") {
        queueMicrotask(() => this.port.onmessage?.({ data: { type: "ready" } }));
      }
    },
  };
}

class FakeContext {
  currentTime = 0;
  sampleRate = lib.contextRate;
  audioWorklet = {
    addModule: async (url: string) => {
      if (url.includes("hush-worklet") && lib.addModuleDelayMs > 0) {
        await new Promise((resolve) => {
          setTimeout(resolve, lib.addModuleDelayMs);
          lib.hushWorkletLoading = true;
        });
      }
      if (url === "gate.js" && lib.gateLoad !== null) {
        await lib.gateLoad;
      }
      if (url === "gate.js" && lib.failGate) {
        throw new Error("gate blocked");
      }
      if (url === "rnn.js" && lib.failRnnoiseWorklet) {
        throw new Error("worklet blocked");
      }
      if (url.includes("hush-worklet") && lib.hush === "no-worklet") {
        throw new Error("worklet blocked");
      }
    },
  };
  createMediaStreamSource = () => ({ connect: vi.fn(), disconnect: vi.fn() });
  createGain = () => ({
    gain: { value: 1, setTargetAtTime: vi.fn() },
    connect: vi.fn(),
    disconnect: vi.fn(),
  });
  createMediaStreamDestination = () => ({ stream: { id: "processed", getTracks: () => [] } });
  resume = async () => undefined;
  close = async () => undefined;
}

function rawStream(id: string) {
  const tracks = [{ stop: vi.fn() }];
  return { id, getAudioTracks: () => [{}], getTracks: () => tracks };
}

const onlineListeners: EventListener[] = [];
let onlineSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  vi.resetModules();
  media.acquireUserMedia.mockReset();
  lib.failRnnoiseWorklet = false;
  lib.failBinary = false;
  lib.binaryLoad = null;
  lib.binaryAsked = false;
  lib.failGate = false;
  lib.gateLoad = null;
  lib.hushModel = true;
  lib.hush = "ready";
  lib.hushMessages = [];
  lib.hushNodes = [];
  lib.contextRate = 48_000;
  lib.modelRevision = 0;
  lib.modelLoad = null;
  lib.modelAsked = false;
  lib.addModuleDelayMs = 0;
  lib.hushWorkletLoading = false;
  lib.storage = true;
  lib.reportMissing.mockReset();
  // Retry loops listen for "online"; take those listeners off after each test.
  const addListener = window.addEventListener.bind(window);
  onlineSpy = vi.spyOn(window, "addEventListener").mockImplementation((type, listener, options) => {
    if (type === "online") {
      onlineListeners.push(listener as EventListener);
    }
    addListener(type, listener, options);
  });
  vi.stubGlobal("AudioContext", FakeContext);
  vi.stubGlobal("AudioWorkletNode", FakeHushNode);
  // A valid, empty WebAssembly module stands in for deepfilter.wasm.
  const emptyWasm = Uint8Array.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(emptyWasm)),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
  onlineSpy?.mockRestore();
  for (const listener of onlineListeners) {
    window.removeEventListener("online", listener);
  }
  onlineListeners.length = 0;
});

async function open(level: boolean | NoiseSuppressionLevel) {
  const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
  const flags = noiseSuppressionFlags(
    level === true ? "enhanced" : level === false ? "standard" : level,
  );
  return await openMicPipeline({ ...DEFAULT_VOICE_SETTINGS, ...flags });
}

describe("openMicPipeline", () => {
  it("opens the microphone once, with the browser's suppression off, when the denoiser runs", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open(true);
    expect(pipeline.enhanced).toBe(true);
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);
    expect(media.acquireUserMedia).toHaveBeenCalledWith(
      expect.objectContaining({ enhanced: true }),
    );
  });

  it("keeps the browser's suppression on when enhanced is not asked for", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open(false);
    expect(pipeline.enhanced).toBe(false);
    expect(media.acquireUserMedia).toHaveBeenCalledWith(
      expect.objectContaining({ enhanced: false }),
    );
  });

  it("never switches the browser's suppression off when the denoiser model cannot load", async () => {
    lib.failBinary = true;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open(true);
    expect(pipeline.enhanced).toBe(false);
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);
    expect(media.acquireUserMedia).toHaveBeenCalledWith(
      expect.objectContaining({ enhanced: false }),
    );
  });

  it("reopens the microphone with the browser's suppression back on if the denoiser fails to start", async () => {
    lib.failRnnoiseWorklet = true;
    media.acquireUserMedia.mockImplementation(async (options: { enhanced: boolean }) =>
      rawStream(options.enhanced ? "no-browser-suppression" : "with-browser-suppression"),
    );
    const pipeline = await open(true);
    expect(pipeline.enhanced).toBe(false);
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(2);
    expect(media.acquireUserMedia).toHaveBeenNthCalledWith(
      1,
      expect.objectContaining({ enhanced: true }),
    );
    expect(media.acquireUserMedia).toHaveBeenNthCalledWith(
      2,
      expect.objectContaining({ enhanced: false }),
    );
  });

  it("reports which denoiser runs", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    expect((await open("enhanced")).denoiser).toBe("rnnoise");
    expect((await open("standard")).denoiser).toBe("none");
    expect((await open("off")).denoiser).toBe("none");
  });
});

describe("openMicPipeline with voice isolation", () => {
  const acquired = () =>
    media.acquireUserMedia.mock.calls.map((call) => (call[0] as { enhanced: boolean }).enhanced);

  it("runs Hush once the model is downloaded, with the browser's suppression off", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("hush");
    expect(pipeline.enhanced).toBe(true);
    expect(acquired()).toEqual([true]);
    const init = lib.hushMessages.find((m) => (m as { type: string }).type === "init") as {
      wasm: unknown;
      model: ArrayBuffer;
    };
    expect(init.wasm).toBeInstanceOf(WebAssembly.Module);
    expect(init.model.byteLength).toBe(16);
  });

  it("frees the worklet's model state when the pipeline stops", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    pipeline.stop();
    expect(lib.hushMessages).toContainEqual({ type: "destroy" });
  });

  it("falls back to RNNoise when the model has not been downloaded", async () => {
    lib.hushModel = false;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("rnnoise");
    expect(acquired()).toEqual([true]);
    expect(lib.hushMessages).toEqual([]);
  });

  it("falls back to RNNoise on the same microphone when Hush fails to start", async () => {
    lib.hush = "error";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("rnnoise");
    expect(acquired()).toEqual([true]);
    expect(lib.hushMessages).toContainEqual({ type: "destroy" });
  });

  it("falls back to RNNoise when the Hush worklet cannot be loaded", async () => {
    lib.hush = "no-worklet";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    expect((await open("voiceIsolation")).denoiser).toBe("rnnoise");
  });

  it("gives up on a Hush that never answers", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.hush = "hang";
      media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
      const result = open("voiceIsolation");
      // Wait (in real time) until the worklet has been sent its model, so the
      // startup timer is certainly armed, then run the fake clock past it.
      await vi.waitFor(() =>
        expect(lib.hushMessages.some((m) => (m as { type: string }).type === "init")).toBe(true),
      );
      await vi.advanceTimersByTimeAsync(30_000);
      expect((await result).denoiser).toBe("rnnoise");
    } finally {
      vi.useRealTimers();
    }
  });

  it("falls back when the Hush files take too long to load", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.modelLoad = new Promise(() => undefined);
      media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
      const result = open("voiceIsolation");
      await vi.waitFor(() => expect(lib.modelAsked).toBe(true));
      await vi.advanceTimersByTimeAsync(11_000);
      expect((await result).denoiser).toBe("rnnoise");
      expect(lib.hushMessages).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("falls back to RNNoise when the context does not run at 48 kHz", async () => {
    lib.contextRate = 44_100;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("rnnoise");
    expect(lib.hushMessages).toEqual([]);
  });

  it("falls back when the Hush node dies while starting", async () => {
    lib.hush = "hang";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const result = open("voiceIsolation");
    await vi.waitFor(() => expect(lib.hushNodes).toHaveLength(1));
    lib.hushNodes[0]?.onprocessorerror?.();
    expect((await result).denoiser).toBe("rnnoise");
  });

  it("releases the first capture when every denoiser fails and the microphone is reopened", async () => {
    lib.hush = "error";
    lib.failRnnoiseWorklet = true;
    const captures: ReturnType<typeof rawStream>[] = [];
    media.acquireUserMedia.mockImplementation(async () => {
      const stream = rawStream(`capture-${captures.length}`);
      captures.push(stream);
      return stream;
    });
    await open("voiceIsolation");
    expect(captures).toHaveLength(2);
    expect(captures[0]?.getTracks()[0]?.stop).toHaveBeenCalled();
  });

  it("reports a node that crashes mid-call once, and skips Hush afterwards", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const onFailed = vi.fn();
    const pipeline = await openMicPipeline(settings, onFailed);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const node = lib.hushNodes.at(-1);
    node?.onprocessorerror?.();
    node?.port.onmessage?.({ data: { type: "error", message: "crashed" } });
    node?.onprocessorerror?.();
    warn.mockRestore();
    expect(onFailed).toHaveBeenCalledTimes(1);
    pipeline.stop();
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
  });

  it("changes the processing key when the model is downloaded or removed, only for Voice isolation", async () => {
    const { micProcessingKey } = await import("../lib/voice/mic-pipeline");
    const isolation = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const enhanced = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("enhanced") };
    const before = micProcessingKey(isolation);
    const beforeEnhanced = micProcessingKey(enhanced);
    lib.modelRevision += 1;
    expect(micProcessingKey(isolation)).not.toBe(before);
    expect(micProcessingKey(enhanced)).toBe(beforeEnhanced);
    expect(micProcessingKey({ ...isolation, inputVolume: 1.7 })).toBe(micProcessingKey(isolation));
  });

  it("sends the runtime as bytes when the browser cannot clone a compiled module", async () => {
    lib.hush = "no-module-clone";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    expect((await open("voiceIsolation")).denoiser).toBe("hush");
    const init = lib.hushMessages.filter((m) => (m as { type: string }).type === "init");
    expect((init.at(-1) as { wasm: unknown }).wasm).toBeInstanceOf(ArrayBuffer);
  });

  it("uses the browser's suppression when neither denoiser can run", async () => {
    lib.hushModel = false;
    lib.failBinary = true;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("none");
    expect(acquired()).toEqual([false]);
  });

  it("reopens the microphone with the browser's suppression back on if both denoisers fail to start", async () => {
    lib.hush = "error";
    lib.failRnnoiseWorklet = true;
    media.acquireUserMedia.mockImplementation(async (options: { enhanced: boolean }) =>
      rawStream(options.enhanced ? "no-browser-suppression" : "with-browser-suppression"),
    );
    const pipeline = await open("voiceIsolation");
    expect(pipeline.denoiser).toBe("none");
    expect(acquired()).toEqual([true, false]);
  });

  it("does not use a denoiser for Enhanced just because the model is downloaded", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    expect((await open("enhanced")).denoiser).toBe("rnnoise");
    expect(lib.hushMessages).toEqual([]);
  });

  it("reports a Hush that breaks mid-call and skips it when the microphone is reopened", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const onFailed = vi.fn();
    const pipeline = await openMicPipeline(settings, onFailed);
    expect(pipeline.denoiser).toBe("hush");
    expect(onFailed).not.toHaveBeenCalled();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    lib.hushNodes.at(-1)?.port.onmessage?.({ data: { type: "error", message: "crashed" } });
    warn.mockRestore();
    expect(onFailed).toHaveBeenCalledTimes(1);
    pipeline.stop();
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
  });

  it("remembers a Hush that failed to start and does not try it again", async () => {
    lib.hush = "error";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
    lib.hush = "ready";
    lib.hushMessages = [];
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
    expect(lib.hushMessages).toEqual([]);
  });

  it("does not remember Hush as broken when the model is just missing", async () => {
    lib.hushModel = false;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
    lib.hushModel = true;
    expect((await openMicPipeline(settings)).denoiser).toBe("hush");
  });

  it("gives loading the worklet and waiting for the model one shared deadline", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    try {
      lib.hush = "hang";
      lib.addModuleDelayMs = 15_000;
      media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
      const result = open("voiceIsolation");
      await vi.waitFor(() => expect(lib.modelAsked).toBe(true));
      // The runtime and the microphone come before the worklet. Moving the clock
      // earlier would use up the 15 s before its timer exists.
      await vi.waitFor(() => expect(lib.hushWorkletLoading).toBe(true));
      await vi.advanceTimersByTimeAsync(15_000);
      await vi.waitFor(() =>
        expect(lib.hushMessages.some((m) => (m as { type: string }).type === "init")).toBe(true),
      );
      // Only 5 s of the 20 s are left, not a fresh 20 s.
      await vi.advanceTimersByTimeAsync(5_500);
      expect((await result).denoiser).toBe("rnnoise");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not ask for the microphone once the request was superseded", async () => {
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("enhanced") };
    await expect(
      openMicPipeline(
        settings,
        () => undefined,
        () => false,
      ),
    ).rejects.toThrow("superseded");
    expect(media.acquireUserMedia).not.toHaveBeenCalled();
  });

  it("releases the microphone when the request is superseded while the browser opens it", async () => {
    const raw = rawStream("raw");
    let current = true;
    media.acquireUserMedia.mockImplementation(async () => {
      current = false;
      return raw;
    });
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("enhanced") };
    await expect(
      openMicPipeline(
        settings,
        () => undefined,
        () => current,
      ),
    ).rejects.toThrow("superseded");
    expect(raw.getTracks()[0]?.stop).toHaveBeenCalled();
  });

  it("stops the capture at once when aborted while Hush builds its model, without any fallback", async () => {
    lib.hush = "hang";
    const raw = rawStream("raw");
    media.acquireUserMedia.mockResolvedValue(raw);
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const controller = new AbortController();
    const result = openMicPipeline(settings, undefined, undefined, controller.signal);
    const rejected = expect(result).rejects.toThrow("superseded");
    await vi.waitFor(() =>
      expect(lib.hushMessages.some((m) => (m as { type: string }).type === "init")).toBe(true),
    );
    controller.abort();
    await rejected;
    expect(raw.getTracks()[0]?.stop).toHaveBeenCalled();
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);
    expect(lib.hushMessages).toContainEqual({ type: "destroy" });

    // Hush is not marked broken and the next open still tries it.
    lib.hush = "ready";
    lib.hushMessages = [];
    expect((await openMicPipeline(settings)).denoiser).toBe("hush");
  });

  it("stops the capture at once when aborted while the noise gate loads, without any fallback", async () => {
    lib.gateLoad = new Promise<void>(() => undefined);
    const raw = rawStream("raw");
    media.acquireUserMedia.mockResolvedValue(raw);
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const controller = new AbortController();
    const result = openMicPipeline(settings, undefined, undefined, controller.signal);
    const rejected = expect(result).rejects.toThrow("superseded");
    await vi.waitFor(() => expect(media.acquireUserMedia).toHaveBeenCalled());
    controller.abort();
    await rejected;
    expect(raw.getTracks()[0]?.stop).toHaveBeenCalled();
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);

    // Hush is not marked broken and the next open still tries it.
    lib.gateLoad = null;
    expect((await openMicPipeline(settings)).denoiser).toBe("hush");
  });

  it("abandons loading the Hush worklet when aborted", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.addModuleDelayMs = 15_000;
      const raw = rawStream("raw");
      media.acquireUserMedia.mockResolvedValue(raw);
      const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
      const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
      const controller = new AbortController();
      const result = openMicPipeline(settings, undefined, undefined, controller.signal);
      const rejected = expect(result).rejects.toThrow("superseded");
      await vi.waitFor(() => expect(media.acquireUserMedia).toHaveBeenCalled());
      // Abort during the load, not in one of the steps before it.
      await vi.waitFor(() => expect(lib.hushWorkletLoading).toBe(true));
      controller.abort();
      await rejected;
      expect(raw.getTracks()[0]?.stop).toHaveBeenCalled();
      expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);
      expect(lib.hushMessages).toEqual([]);
      lib.addModuleDelayMs = 0;
      expect((await openMicPipeline(settings)).denoiser).toBe("hush");
    } finally {
      vi.useRealTimers();
    }
  });

  it("is not affected by an abort after startup settled", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const controller = new AbortController();
    const pipeline = await openMicPipeline(settings, undefined, undefined, controller.signal);
    controller.abort();
    expect(pipeline.denoiser).toBe("hush");
    expect(lib.hushMessages).not.toContainEqual({ type: "destroy" });
    expect((await openMicPipeline(settings)).denoiser).toBe("hush");
  });

  it("stops the capture the moment it aborts, even while the fallback is still loading", async () => {
    lib.hush = "error";
    let finishLoad: () => void = () => undefined;
    lib.binaryLoad = new Promise<void>((resolve) => {
      finishLoad = resolve;
    });
    const raw = rawStream("raw");
    media.acquireUserMedia.mockResolvedValue(raw);
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const controller = new AbortController();
    const result = openMicPipeline(settings, undefined, undefined, controller.signal);
    const rejected = expect(result).rejects.toThrow("superseded");
    // Hush failed to start and the RNNoise binary load is now pending.
    await vi.waitFor(() => expect(lib.binaryAsked).toBe(true));
    expect(raw.getTracks()[0]?.stop).not.toHaveBeenCalled();
    controller.abort();
    // No await: the tracks must stop in the abort itself.
    expect(raw.getTracks()[0]?.stop).toHaveBeenCalled();
    finishLoad();
    await rejected;
  });

  it("falls back to the browser's suppression when the RNNoise download stalls", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.hush = "error";
      lib.binaryLoad = new Promise<void>(() => undefined);
      media.acquireUserMedia
        .mockResolvedValueOnce(rawStream("raw"))
        .mockResolvedValueOnce(rawStream("plain"));
      const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
      const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
      const result = openMicPipeline(settings);
      await vi.waitFor(() => expect(lib.binaryAsked).toBe(true));
      await vi.advanceTimersByTimeAsync(10_000);
      const pipeline = await result;
      expect(pipeline.denoiser).toBe("none");
      // Reopened with the browser's own suppression on, not left unprocessed.
      expect(acquired()).toEqual([true, false]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not stop an installed pipeline's tracks when aborted afterwards", async () => {
    const raw = rawStream("raw");
    media.acquireUserMedia.mockResolvedValue(raw);
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    const controller = new AbortController();
    const pipeline = await openMicPipeline(settings, undefined, undefined, controller.signal);
    controller.abort();
    expect(pipeline.denoiser).toBe("hush");
    expect(raw.getTracks()[0]?.stop).not.toHaveBeenCalled();
  });

  it("does not mark Hush broken when the shared noise-gate module fails", async () => {
    lib.failGate = true;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).denoiser).toBe("none");
    lib.failGate = false;
    expect((await openMicPipeline(settings)).denoiser).toBe("hush");
  });

  it("marks Hush broken when the context is not 48 kHz", async () => {
    lib.contextRate = 44_100;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    await openMicPipeline(settings);
    lib.contextRate = 48_000;
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
  });

  it("remembers a failed Hush prepare until the model changes", async () => {
    const fetchMock = vi.fn(async () => {
      throw new Error("offline");
    });
    vi.stubGlobal("fetch", fetchMock);
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect((await openMicPipeline(settings)).denoiser).toBe("rnnoise");
    expect(fetchMock).toHaveBeenCalledTimes(1);
    // A download or removal allows one more try.
    lib.modelRevision += 1;
    await openMicPipeline(settings);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("keeps flagging a Voice isolation that stays skipped after a failure", async () => {
    lib.hush = "error";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(true);
    // Hush is skipped afterwards, but the failure is remembered and still reported.
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(true);
  });

  it("flags a remembered failed prepare on later opens", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("offline");
      }),
    );
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(true);
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(true);
  });

  it("flags a failed prepare but not a missing model or a running Hush", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(false);
    lib.hushModel = false;
    expect((await openMicPipeline(settings)).voiceIsolationFailed).toBe(false);
    lib.hushModel = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("offline");
      }),
    );
    // The runtime from the first open is cached, so a new revision does not refetch it;
    // reset the module so this open has to load it.
    vi.resetModules();
    const fresh = await import("../lib/voice/mic-pipeline");
    expect((await fresh.openMicPipeline(settings)).voiceIsolationFailed).toBe(true);
  });

  it("does not reopen the microphone for the browser fallback once superseded", async () => {
    lib.hush = "error";
    lib.failRnnoiseWorklet = true;
    media.acquireUserMedia.mockImplementation(async () => rawStream("raw"));
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    // Current for the first open, superseded by the time of the fallback reopen.
    let checks = 0;
    await expect(
      openMicPipeline(
        settings,
        () => undefined,
        () => {
          checks += 1;
          return checks <= 2;
        },
      ),
    ).rejects.toThrow("superseded");
    expect(media.acquireUserMedia).toHaveBeenCalledTimes(1);
  });

  it("releases the browser fallback capture if the request is superseded while it opens", async () => {
    lib.hush = "error";
    lib.failRnnoiseWorklet = true;
    const plain = rawStream("plain");
    let current = true;
    media.acquireUserMedia.mockImplementation(async (options: { enhanced: boolean }) => {
      if (options.enhanced) {
        return rawStream("raw");
      }
      current = false;
      return plain;
    });
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
    await expect(
      openMicPipeline(
        settings,
        () => undefined,
        () => current,
      ),
    ).rejects.toThrow("superseded");
    expect(plain.getTracks()[0]?.stop).toHaveBeenCalled();
  });
});

describe("the level that actually runs", () => {
  const isolation = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };

  async function openWith(settings: typeof isolation) {
    const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
    return await openMicPipeline(settings);
  }

  it("reports each level and no fallback when nothing was lost", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    for (const level of ["off", "standard", "enhanced", "voiceIsolation"] as const) {
      const pipeline = await open(level);
      expect([level, pipeline.level, pipeline.fallback]).toEqual([level, level, null]);
    }
  });

  it("reports the model as missing when Voice isolation asked for it", async () => {
    lib.hushModel = false;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await open("voiceIsolation");
    expect(pipeline.level).toBe("enhanced");
    expect(pipeline.fallback).toBe("model-missing");
    expect(pipeline.voiceIsolationFailed).toBe(false);
    expect(lib.reportMissing).toHaveBeenCalledTimes(1);
  });

  it("reports a Hush that failed, and a model that is missing with no denoiser at all", async () => {
    lib.hush = "error";
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const failed = await open("voiceIsolation");
    expect(failed.level).toBe("enhanced");
    expect(failed.fallback).toBe("failed");
    expect(failed.voiceIsolationFailed).toBe(true);
    expect(failed.voiceIsolationRetrying).toBe(false);
    expect(lib.reportMissing).not.toHaveBeenCalled();

    vi.resetModules();
    lib.hush = "ready";
    lib.hushModel = false;
    lib.failBinary = true;
    const missing = await open("voiceIsolation");
    expect(missing.level).toBe("standard");
    expect(missing.fallback).toBe("model-missing");
  });

  it("reports an unsupported device and a denoiser that cannot run as unavailable", async () => {
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    lib.storage = false;
    const unsupported = await open("voiceIsolation");
    expect(unsupported.level).toBe("enhanced");
    expect(unsupported.fallback).toBe("unavailable");
    expect(lib.reportMissing).not.toHaveBeenCalled();

    vi.resetModules();
    lib.failBinary = true;
    const none = await open("enhanced");
    expect(none.level).toBe("standard");
    expect(none.fallback).toBe("unavailable");
  });

  it("reports Off when the browser's suppression is off and no denoiser runs", async () => {
    lib.failBinary = true;
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    expect((await openWith({ ...isolation, ...noiseSuppressionFlags("off") })).level).toBe("off");
  });

  it("flags a failed runtime load as one that will be retried", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new Error("offline");
      }),
    );
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const pipeline = await openWith(isolation);
    expect(pipeline.fallback).toBe("failed");
    expect(pipeline.voiceIsolationRetrying).toBe(true);
  });
});

describe("a Hush model read that stalls", () => {
  it("is remembered but not retried in the background, and is not reported as retrying", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.modelLoad = new Promise(() => undefined);
      const fetchMock = vi.fn(
        async () => new Response(Uint8Array.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0])),
      );
      vi.stubGlobal("fetch", fetchMock);
      media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
      const mod = await import("../lib/voice/mic-pipeline");
      const listener = vi.fn();
      mod.subscribeVoiceIsolationAvailable(listener);
      const settings = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
      const result = mod.openMicPipeline(settings);
      await vi.waitFor(() => expect(lib.modelAsked).toBe(true));
      await vi.advanceTimersByTimeAsync(11_000);
      const pipeline = await result;
      expect(pipeline.denoiser).toBe("rnnoise");
      expect(pipeline.fallback).toBe("failed");
      expect(pipeline.voiceIsolationRetrying).toBe(false);
      expect(vi.getTimerCount()).toBe(0);
      await vi.advanceTimersByTimeAsync(400_000);
      expect(fetchMock).not.toHaveBeenCalled();
      expect(listener).not.toHaveBeenCalled();
      // Still remembered: the next open skips Hush without asking for the model again.
      lib.modelAsked = false;
      const again = await mod.openMicPipeline(settings);
      expect(again.voiceIsolationFailed).toBe(true);
      expect(again.voiceIsolationRetrying).toBe(false);
      expect(lib.modelAsked).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("recovering from a failed Hush runtime load", () => {
  const isolation = { ...DEFAULT_VOICE_SETTINGS, ...noiseSuppressionFlags("voiceIsolation") };
  const emptyWasm = Uint8Array.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);

  async function failFirstOpen() {
    const fetchMock = vi.fn(async () => {
      throw new Error("offline");
    });
    vi.stubGlobal("fetch", fetchMock);
    media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
    const mod = await import("../lib/voice/mic-pipeline");
    expect((await mod.openMicPipeline(isolation)).denoiser).toBe("rnnoise");
    const listener = vi.fn();
    mod.subscribeVoiceIsolationAvailable(listener);
    return { mod, fetchMock, listener };
  }

  it("retries after 10 s and, on success, forgets the failure and tells subscribers", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { mod, fetchMock, listener } = await failFirstOpen();
      await vi.advanceTimersByTimeAsync(9_999);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      expect(listener).not.toHaveBeenCalled();
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response(emptyWasm)),
      );
      await vi.advanceTimersByTimeAsync(1);
      await vi.waitFor(() => expect(listener).toHaveBeenCalledTimes(1));
      // The remembered failure is gone, so the next open runs Hush.
      expect((await mod.openMicPipeline(isolation)).denoiser).toBe("hush");
    } finally {
      vi.useRealTimers();
    }
  });

  it("backs off to 60 s and then 5 min, and stops at one loop at a time", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { mod, fetchMock, listener } = await failFirstOpen();
      // A second failure at a new revision does not start a second loop.
      lib.modelRevision += 1;
      await mod.openMicPipeline(isolation);
      expect(fetchMock).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(fetchMock).toHaveBeenCalledTimes(3);
      await vi.advanceTimersByTimeAsync(59_999);
      expect(fetchMock).toHaveBeenCalledTimes(3);
      await vi.advanceTimersByTimeAsync(1);
      expect(fetchMock).toHaveBeenCalledTimes(4);
      await vi.advanceTimersByTimeAsync(299_999);
      expect(fetchMock).toHaveBeenCalledTimes(4);
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response(emptyWasm)),
      );
      await vi.advanceTimersByTimeAsync(1);
      await vi.waitFor(() => expect(listener).toHaveBeenCalledTimes(1));
    } finally {
      vi.useRealTimers();
    }
  });

  it("lets a later failure start a new loop once every retry has failed", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { mod, fetchMock } = await failFirstOpen();
      for (const delay of [10_000, 60_000, 300_000]) {
        await vi.advanceTimersByTimeAsync(delay);
      }
      expect(fetchMock).toHaveBeenCalledTimes(4);
      expect(vi.getTimerCount()).toBe(0);
      // A new revision allows another prepare, whose failure starts a fresh loop.
      lib.modelRevision += 1;
      await mod.openMicPipeline(isolation);
      expect(fetchMock).toHaveBeenCalledTimes(5);
      expect(vi.getTimerCount()).toBe(1);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(fetchMock).toHaveBeenCalledTimes(6);
    } finally {
      vi.useRealTimers();
    }
  });

  it("still retries when the browser comes back online after every timed retry failed", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { fetchMock, listener } = await failFirstOpen();
      for (const delay of [10_000, 60_000, 300_000]) {
        await vi.advanceTimersByTimeAsync(delay);
      }
      expect(fetchMock).toHaveBeenCalledTimes(4);
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response(emptyWasm)),
      );
      window.dispatchEvent(new Event("online"));
      await vi.waitFor(() => expect(listener).toHaveBeenCalledTimes(1));
    } finally {
      vi.useRealTimers();
    }
  });

  it("replaces an idle loop rather than running two", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { mod, fetchMock } = await failFirstOpen();
      for (const delay of [10_000, 60_000, 300_000]) {
        await vi.advanceTimersByTimeAsync(delay);
      }
      lib.modelRevision += 1;
      await mod.openMicPipeline(isolation);
      expect(fetchMock).toHaveBeenCalledTimes(5);
      // One online event makes one attempt: the idle loop no longer listens.
      window.dispatchEvent(new Event("online"));
      await vi.advanceTimersByTimeAsync(0);
      expect(fetchMock).toHaveBeenCalledTimes(6);
    } finally {
      vi.useRealTimers();
    }
  });

  it("retries when the browser comes back online", async () => {
    const { fetchMock, listener } = await failFirstOpen();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(emptyWasm)),
    );
    window.dispatchEvent(new Event("online"));
    await vi.waitFor(() => expect(listener).toHaveBeenCalledTimes(1));
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("ignores an online event during an attempt and does not double up the schedule", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { fetchMock } = await failFirstOpen();
      let rejectFetch: (error: unknown) => void = () => undefined;
      const attempt = vi.fn(
        () =>
          new Promise<Response>((_, reject) => {
            rejectFetch = reject;
          }),
      );
      vi.stubGlobal("fetch", attempt);
      // Online while waiting on the 10 s timer: attempts now.
      window.dispatchEvent(new Event("online"));
      expect(attempt).toHaveBeenCalledTimes(1);
      // Online during that attempt is ignored.
      window.dispatchEvent(new Event("online"));
      expect(attempt).toHaveBeenCalledTimes(1);
      attempt.mockImplementation(async () => {
        throw new Error("offline");
      });
      rejectFetch(new Error("offline"));
      await vi.advanceTimersByTimeAsync(0);
      // Exactly one timer is waiting: the 60 s one.
      expect(vi.getTimerCount()).toBe(1);
      await vi.advanceTimersByTimeAsync(59_999);
      expect(attempt).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(attempt).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(299_999);
      expect(attempt).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(1);
      expect(attempt).toHaveBeenCalledTimes(3);
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not start retrying once Hush is marked broken", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      lib.hush = "error";
      media.acquireUserMedia.mockResolvedValue(rawStream("raw"));
      const fetchMock = vi.fn(async () => new Response(emptyWasm));
      vi.stubGlobal("fetch", fetchMock);
      const { openMicPipeline } = await import("../lib/voice/mic-pipeline");
      await openMicPipeline(isolation);
      expect(fetchMock).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(600_000);
      expect(fetchMock).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
