/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import {
  type NoiseSuppressionLevel,
  noiseSuppressionLevel,
  type VoiceDeviceSettings,
} from "@aulora/core";
import noiseGateWorkletUrl from "@sapphi-red/web-noise-suppressor/noiseGateWorklet.js?url";
import rnnoiseWasmUrl from "@sapphi-red/web-noise-suppressor/rnnoise.wasm?url";
import rnnoiseSimdWasmUrl from "@sapphi-red/web-noise-suppressor/rnnoise_simd.wasm?url";
import rnnoiseWorkletUrl from "@sapphi-red/web-noise-suppressor/rnnoiseWorklet.js?url";
import deepfilterWasmUrl from "../../assets/deepfilter/deepfilter.wasm?url";
import { audioContextCtor } from "./audio-context";
import {
  hushModelRevision,
  hushModelStorageAvailable,
  loadHushModel,
  reportHushModelMissing,
} from "./hush-model";
import hushWorkletUrl from "./hush-worklet.js?url";
import { acquireUserMedia } from "./media";

/**
 * The client-side microphone chain, applied with WebAudio so the settings change
 * what peers actually hear:
 *
 *   mic -> [RNNoise | Hush] -> [noise gate] -> input gain -> processed stream
 *
 * Everything runs in an AudioWorklet on the audio thread, so it keeps working
 * when the call window is hidden or in another tab, unlike a timer-driven gate
 * which the browser throttles. RNNoise (a small recurrent network, BSD-3) removes
 * keyboard clatter, fans and room noise that the browser's own suppression
 * leaves behind. It needs 48 kHz audio and WebAssembly. Hush ("Voice isolation")
 * also removes other people's voices; it is a downloaded model run through
 * DeepFilterNet's runtime inside its own worklet, which resamples to the 16 kHz
 * it was trained at and back, so the context stays at 48 kHz.
 */
export interface MicPipeline {
  readonly stream: MediaStream;
  /** Whether a learned denoiser (of either kind) is actually running. */
  readonly enhanced: boolean;
  /** Which denoiser is actually running, which can be less than was asked for. */
  readonly denoiser: Denoiser;
  /** Whether Voice isolation was tried for this open but a lower level runs instead. */
  readonly voiceIsolationFailed: boolean;
  /** Whether that failure is only the runtime load, which is retried in the background. */
  readonly voiceIsolationRetrying: boolean;
  /** The noise suppression level that is actually running. */
  readonly level: NoiseSuppressionLevel;
  /** Why `level` is lower than the settings asked for; `null` when it is not. */
  readonly fallback: MicFallback | null;
  setSettings(settings: VoiceDeviceSettings): void;
  stop(): void;
}

export type MicFallback = "model-missing" | "failed" | "unavailable";

/** What the building steps return; `openMicPipeline` adds what it knows about the open. */
type BuiltPipeline = Omit<
  MicPipeline,
  "level" | "fallback" | "voiceIsolationFailed" | "voiceIsolationRetrying"
>;

export type Denoiser = "none" | "rnnoise" | "hush";

/** The context rate for both denoisers: RNNoise needs it, Hush resamples from it. */
const DENOISER_SAMPLE_RATE = 48_000;
/** How long Hush may take to build its model before it is given up on. */
const HUSH_READY_TIMEOUT_MS = 20_000;
/** How long loading the Hush model and runtime may delay opening the microphone. */
const HUSH_PREPARE_TIMEOUT_MS = 10_000;
/** How long the RNNoise files may take to load before falling back further. */
const RNNOISE_START_TIMEOUT_MS = 10_000;

const SUPERSEDED = "The microphone request was superseded";
/** Waits before each background retry of loading the Hush runtime. */
const HUSH_RETRY_DELAYS_MS = [10_000, 60_000, 300_000];

/** Rejects with SUPERSEDED as soon as `signal` aborts; the work itself is not cancelled. */
function rejectOnAbort<T>(work: Promise<T>, signal: AbortSignal | undefined): Promise<T> {
  if (signal === undefined) {
    return work;
  }
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new Error(SUPERSEDED));
    const done = () => signal.removeEventListener("abort", onAbort);
    signal.addEventListener("abort", onAbort, { once: true });
    work.then(
      (value) => {
        done();
        resolve(value);
      },
      (error: unknown) => {
        done();
        reject(error);
      },
    );
    if (signal.aborted) {
      onAbort();
    }
  });
}

/** Rejects if `work` has not settled after `ms`; the work itself is not cancelled. */
function withTimeout<T>(work: Promise<T>, ms: number, message: string): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(message)), ms);
    work.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (error: unknown) => {
        clearTimeout(timer);
        reject(error);
      },
    );
  });
}

/** Identifies the capture constraints that require a fresh `getUserMedia`. */
export function micProcessingKey(settings: VoiceDeviceSettings): string {
  const flags = [
    settings.echoCancellation,
    settings.noiseSuppression,
    settings.enhancedNoiseSuppression,
    settings.voiceIsolation,
    settings.autoGainControl,
  ]
    .map((flag) => (flag ? 1 : 0))
    .join(":");
  // Downloading or deleting the Hush model changes what Voice isolation runs
  // without changing any flag, so it has to reopen the microphone too.
  return noiseSuppressionLevel(settings) === "voiceIsolation"
    ? `${flags}:m${hushModelRevision()}`
    : flags;
}

type Suppressor = typeof import("@sapphi-red/web-noise-suppressor");
type GateNode = InstanceType<Suppressor["NoiseGateWorkletNode"]>;

/**
 * The library subclasses `AudioWorkletNode` when it is evaluated, so importing it
 * eagerly would throw in any browser without AudioWorklet and put it in the main
 * bundle for everyone. Load it only when a call needs it.
 */
let suppressorModule: Promise<Suppressor> | null = null;

function suppressor(): Promise<Suppressor> {
  suppressorModule ??= import("@sapphi-red/web-noise-suppressor");
  return suppressorModule;
}

/** The gate's open level in dBFS for the 0..1 slider; `null` means no gate. */
export function gateOpenThresholdDb(threshold: number): number | null {
  if (threshold <= 0) {
    return null;
  }
  return -75 + Math.min(1, threshold) * 45;
}

let rnnoiseBinary: Promise<ArrayBuffer> | null = null;

function loadBinary(): Promise<ArrayBuffer> {
  rnnoiseBinary ??= suppressor()
    .then(({ loadRnnoise }) => loadRnnoise({ url: rnnoiseWasmUrl, simdUrl: rnnoiseSimdWasmUrl }))
    .catch((error: unknown) => {
      // Do not cache a failure: a flaky network should be retried next call.
      rnnoiseBinary = null;
      throw error;
    });
  return rnnoiseBinary;
}

/**
 * Whether the denoiser can run here, and the model loaded if so. Called before
 * the microphone is opened: the browser's own suppression is only switched off
 * when this resolves `true`, so a failure never leaves the mic unprocessed.
 */
export async function enhancedNoiseSuppressionAvailable(): Promise<boolean> {
  if (!webAudioWorkletsSupported()) {
    return false;
  }
  try {
    // A stalled download counts as unavailable, so the next level down is used.
    await withTimeout(
      loadBinary(),
      RNNOISE_START_TIMEOUT_MS,
      "Enhanced noise suppression timed out while loading",
    );
    return true;
  } catch {
    return false;
  }
}

function webAudioWorkletsSupported(): boolean {
  return (
    audioContextCtor() !== null &&
    typeof AudioWorkletNode !== "undefined" &&
    typeof WebAssembly !== "undefined"
  );
}

/** What Hush needs on the main thread: the compiled runtime and the model. */
interface HushAssets {
  readonly module: WebAssembly.Module;
  /** The same runtime as bytes, for browsers that cannot post a compiled module. */
  readonly wasm: ArrayBuffer;
  readonly model: Uint8Array<ArrayBuffer>;
}

interface HushRuntime {
  readonly module: WebAssembly.Module;
  readonly wasm: ArrayBuffer;
}

let hushRuntime: Promise<HushRuntime> | null = null;
/**
 * Set when Hush failed to start or while running. It is not tried again until
 * the page reloads, so a model that breaks cannot fail over and over.
 */
let hushBroken = false;
/**
 * The model revision at which loading the Hush runtime last failed or timed out.
 * Hush is skipped until a download or removal changes the revision, so a slow or
 * failing runtime does not delay every microphone open.
 */
let hushPrepareFailedAt: number | null = null;
/** Whether that failure was the runtime load, which the background retry can fix. */
let hushPrepareRetryable = false;
const availableListeners = new Set<() => void>();
let hushRetrying = false;
/** Ends a retry loop that is out of timed attempts but still waits for "online". */
let stopIdleHushRetry: (() => void) | null = null;

/** Calls `listener` when a failed Hush runtime load has recovered in the background. */
export function subscribeVoiceIsolationAvailable(listener: () => void): () => void {
  availableListeners.add(listener);
  return () => {
    availableListeners.delete(listener);
  };
}

/**
 * Retries loading the runtime after a failure: after 10 s, 60 s and 5 min, and
 * whenever the browser comes back online. One loop at a time.
 */
function startHushRetry(): void {
  if (hushBroken || hushRetrying) {
    return;
  }
  // An earlier loop that ran out of timed attempts may still be waiting for
  // the browser to come back online; this loop replaces it.
  stopIdleHushRetry?.();
  stopIdleHushRetry = null;
  hushRetrying = true;
  let attempt = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  // One attempt at a time: an online event during one must not start another.
  let inFlight = false;
  // Set once a newer loop has replaced this one; its late results then change
  // nothing but the shared memo, which only ever clears on success.
  let replaced = false;
  const detach = () => {
    if (timer !== null) {
      clearTimeout(timer);
    }
    timer = null;
    if (typeof window !== "undefined") {
      window.removeEventListener("online", retry);
    }
  };
  const replace = () => {
    replaced = true;
    detach();
  };
  const stop = () => {
    detach();
    if (replaced) {
      return;
    }
    hushRetrying = false;
    if (stopIdleHushRetry === replace) {
      stopIdleHushRetry = null;
    }
  };
  const schedule = () => {
    if (replaced) {
      return;
    }
    const delay = HUSH_RETRY_DELAYS_MS[attempt];
    attempt += 1;
    if (delay === undefined) {
      // Out of timed attempts. Keep retrying when the browser comes back
      // online, but let a later failure start a fresh loop that replaces this.
      hushRetrying = false;
      stopIdleHushRetry = replace;
      return;
    }
    timer = setTimeout(retry, delay);
  };
  function retry(): void {
    if (inFlight || replaced) {
      return;
    }
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
    if (hushBroken) {
      stop();
      return;
    }
    inFlight = true;
    loadHushRuntime().then(
      () => {
        inFlight = false;
        stop();
        hushPrepareFailedAt = null;
        hushPrepareRetryable = false;
        for (const listener of [...availableListeners]) {
          listener();
        }
      },
      () => {
        inFlight = false;
        schedule();
      },
    );
  }
  if (typeof window !== "undefined") {
    window.addEventListener("online", retry);
  }
  schedule();
}

function loadHushRuntime(): Promise<HushRuntime> {
  hushRuntime ??= (async () => {
    const response = await fetch(
      deepfilterWasmUrl,
      typeof AbortSignal.timeout === "function"
        ? { signal: AbortSignal.timeout(HUSH_PREPARE_TIMEOUT_MS) }
        : undefined,
    );
    if (!response.ok) {
      throw new Error(`deepfilter.wasm: HTTP ${response.status}`);
    }
    const wasm = await response.arrayBuffer();
    return { module: await WebAssembly.compile(wasm), wasm };
  })().catch((error: unknown) => {
    hushRuntime = null;
    throw error;
  });
  return hushRuntime;
}

/**
 * Whether Voice isolation could run on this device if its model were
 * downloaded: it needs WebAssembly, AudioWorklet and somewhere to keep the model.
 */
export function voiceIsolationSupported(): boolean {
  return webAudioWorkletsSupported() && hushModelStorageAvailable();
}

interface PreparedHush {
  readonly assets: HushAssets | null;
  readonly failed: boolean;
  /** Why there are no assets when that is not a failure. */
  readonly skipped: "unavailable" | "model-missing" | null;
}

/**
 * The verified model and compiled runtime, or `null` assets when the model has
 * not been downloaded or anything needed cannot load. `failed` is set when Hush
 * was worth trying but its files did not load, or an earlier failure is remembered. Called before the microphone is
 * opened, like {@link enhancedNoiseSuppressionAvailable}.
 */
async function prepareHush(): Promise<PreparedHush> {
  if (!voiceIsolationSupported()) {
    return { assets: null, failed: false, skipped: "unavailable" };
  }
  // A remembered failure still counts as failed, so the person is told.
  if (hushBroken) {
    return { assets: null, failed: true, skipped: null };
  }
  const revision = hushModelRevision();
  if (hushPrepareFailedAt === revision) {
    return { assets: null, failed: true, skipped: null };
  }
  // One deadline covers reading the model and loading the runtime.
  const deadline = Date.now() + HUSH_PREPARE_TIMEOUT_MS;
  let model: Uint8Array<ArrayBuffer> | null;
  try {
    model = await withTimeout(
      loadHushModel(),
      HUSH_PREPARE_TIMEOUT_MS,
      "Voice isolation timed out while reading its model",
    );
  } catch {
    // The background retry only reloads the runtime, so it cannot fix this.
    hushPrepareFailedAt = revision;
    hushPrepareRetryable = false;
    return { assets: null, failed: true, skipped: null };
  }
  if (model === null) {
    // The settings may still say the model is here (e.g. the cache was evicted).
    reportHushModelMissing();
    return { assets: null, failed: false, skipped: "model-missing" };
  }
  try {
    const runtime = await withTimeout(
      loadHushRuntime(),
      Math.max(0, deadline - Date.now()),
      "Voice isolation timed out while loading its runtime",
    );
    return { assets: { ...runtime, model }, failed: false, skipped: null };
  } catch {
    hushPrepareFailedAt = revision;
    hushPrepareRetryable = true;
    startHushRetry();
    return { assets: null, failed: true, skipped: null };
  }
}

const NO_PIPELINE = (stream: MediaStream): BuiltPipeline => ({
  stream,
  enhanced: false,
  denoiser: "none",
  setSettings: () => {},
  stop: () => {},
});

async function createContext(denoiser: Denoiser): Promise<AudioContext | null> {
  const Ctor = audioContextCtor();
  if (Ctor === null) {
    return null;
  }
  try {
    const context =
      denoiser !== "none"
        ? new Ctor({ sampleRate: DENOISER_SAMPLE_RATE, latencyHint: "interactive" })
        : new Ctor({ latencyHint: "interactive" });
    // Not awaited: while the browser withholds audio autoplay `resume()` stays
    // pending, and joining a call must not wait on it.
    void context.resume().catch(() => undefined);
    return context;
  } catch {
    return null;
  }
}

/** A denoiser node in the chain and how to release what it holds. */
interface DenoiserNode {
  readonly node: AudioNode;
  destroy(): void;
}

/** Starts the Hush worklet; any failure to start it rules Hush out for the session. */
async function buildHush(
  context: AudioContext,
  assets: HushAssets,
  onFailed: () => void,
  signal: AbortSignal | undefined,
): Promise<DenoiserNode> {
  try {
    return await startHush(context, assets, onFailed, signal);
  } catch (error) {
    // A cancelled start says nothing about Hush itself.
    if (signal?.aborted !== true) {
      hushBroken = true;
    }
    throw error;
  }
}

/** Starts the Hush worklet and resolves once it has built its model. */
async function startHush(
  context: AudioContext,
  assets: HushAssets,
  onFailed: () => void,
  signal: AbortSignal | undefined,
): Promise<DenoiserNode> {
  // One deadline covers loading the module and waiting for the model.
  const deadline = Date.now() + HUSH_READY_TIMEOUT_MS;
  await rejectOnAbort(
    withTimeout(
      context.audioWorklet.addModule(hushWorkletUrl),
      HUSH_READY_TIMEOUT_MS,
      "Voice isolation timed out while loading",
    ),
    signal,
  );
  if (signal?.aborted === true) {
    throw new Error(SUPERSEDED);
  }
  const node = new AudioWorkletNode(context, "aulora-hush", {
    numberOfInputs: 1,
    numberOfOutputs: 1,
    outputChannelCount: [1],
    channelCount: 1,
    channelCountMode: "explicit",
  });
  const destroy = () => {
    try {
      node.port.postMessage({ type: "destroy" });
    } catch {
      // The port is already closed.
    }
    node.port.onmessage = null;
    node.onprocessorerror = null;
    node.port.close();
  };
  // Either the worklet reports a failure or the node dies (a trap in the wasm
  // throws out of `process`); both end Voice isolation, once.
  let failedWhileRunning = false;
  const failWhileRunning = (message: string | undefined) => {
    if (failedWhileRunning) {
      return;
    }
    failedWhileRunning = true;
    console.warn("Voice isolation stopped:", message);
    hushBroken = true;
    onFailed();
  };
  try {
    await new Promise<void>((resolve, reject) => {
      // Aborting later (a newer request) must not touch an installed pipeline,
      // so the listener goes as soon as startup settles.
      const onAbort = () => {
        settle();
        reject(new Error(SUPERSEDED));
      };
      const settle = () => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
      };
      const timer = setTimeout(
        () => {
          settle();
          reject(new Error("Voice isolation timed out while loading"));
        },
        Math.max(0, deadline - Date.now()),
      );
      signal?.addEventListener("abort", onAbort, { once: true });
      node.onprocessorerror = () => {
        settle();
        reject(new Error("Voice isolation stopped while loading"));
      };
      node.port.onmessage = (event: MessageEvent<{ type?: string; message?: string }>) => {
        if (event.data?.type === "ready") {
          settle();
          // The worklet goes silent rather than pass the raw voice on, so the
          // owner must reopen the microphone with another denoiser.
          node.port.onmessage = (late) => {
            if (late.data?.type === "error") {
              failWhileRunning(late.data.message);
            }
          };
          node.onprocessorerror = () => failWhileRunning("the audio node crashed");
          resolve();
        } else if (event.data?.type === "error") {
          settle();
          reject(new Error(event.data.message ?? "Voice isolation failed to start"));
        }
      };
      const model = assets.model;
      const message = { type: "init", model: model.buffer, attenuationLimitDb: 100 };
      try {
        node.port.postMessage({ ...message, wasm: assets.module }, [model.buffer]);
      } catch {
        // This browser cannot post a compiled module to a worklet; the worklet
        // compiles the bytes itself.
        node.port.postMessage({ ...message, wasm: assets.wasm }, [model.buffer]);
      }
    });
  } catch (error) {
    destroy();
    throw error;
  }
  return { node, destroy };
}

/** Loads the worklet modules and builds the optional denoiser node. */
async function buildDenoiser(
  context: AudioContext,
  denoiser: Denoiser,
  hush: HushAssets | null,
  onFailed: () => void,
  signal: AbortSignal | undefined,
): Promise<DenoiserNode | null> {
  await rejectOnAbort(context.audioWorklet.addModule(noiseGateWorkletUrl), signal);
  if (denoiser === "none") {
    return null;
  }
  if (denoiser === "hush") {
    if (hush === null) {
      throw new Error("Voice isolation assets are missing");
    }
    return await buildHush(context, hush, onFailed, signal);
  }
  // Bounded so a stalled download falls back to the browser's suppression
  // instead of leaving the captured microphone with no output.
  const { RnnoiseWorkletNode, wasmBinary } = await withTimeout(
    (async () => {
      const lib = await rejectOnAbort(suppressor(), signal);
      await rejectOnAbort(context.audioWorklet.addModule(rnnoiseWorkletUrl), signal);
      return {
        RnnoiseWorkletNode: lib.RnnoiseWorkletNode,
        wasmBinary: await rejectOnAbort(loadBinary(), signal),
      };
    })(),
    RNNOISE_START_TIMEOUT_MS,
    "Enhanced noise suppression timed out while loading",
  );
  const node = new RnnoiseWorkletNode(context, { maxChannels: 1, wasmBinary });
  return { node, destroy: () => node.destroy() };
}

function buildGate(lib: Suppressor, context: AudioContext, threshold: number): GateNode | null {
  const open = gateOpenThresholdDb(threshold);
  if (open === null) {
    return null;
  }
  return new lib.NoiseGateWorkletNode(context, {
    openThreshold: open,
    // A few dB of hysteresis stops the gate chattering on a level at the edge.
    closeThreshold: open - 6,
    holdMs: 250,
    maxChannels: 1,
  });
}

/**
 * Builds the chain for a captured microphone stream. `denoiser` should come from
 * the availability checks. Degrades to the raw stream when WebAudio is missing,
 * and, if the denoiser fails to start, to the next one down: Hush, then RNNoise,
 * then a chain without a denoiser.
 */
export async function createMicPipeline(
  stream: MediaStream,
  settings: VoiceDeviceSettings,
  denoiser: Denoiser,
  hush: HushAssets | null = null,
  onDenoiserFailed: () => void = () => undefined,
  signal?: AbortSignal,
): Promise<BuiltPipeline> {
  if (stream.getAudioTracks().length === 0) {
    return NO_PIPELINE(stream);
  }
  const context = await createContext(denoiser);
  if (context === null) {
    return NO_PIPELINE(stream);
  }
  try {
    if (denoiser === "hush" && context.sampleRate !== DENOISER_SAMPLE_RATE) {
      // Hush's resampler assumes 48 kHz; fall back rather than pitch-shift the voice.
      hushBroken = true;
      throw new Error(`Voice isolation needs a ${DENOISER_SAMPLE_RATE} Hz context`);
    }
    return await assemble(context, stream, settings, denoiser, hush, onDenoiserFailed, signal);
  } catch {
    if (signal?.aborted === true) {
      // Stop the mic first: closing the context can be slow.
      releaseTracks(stream);
      await context.close().catch(() => undefined);
      throw new Error(SUPERSEDED);
    }
    await context.close().catch(() => undefined);
    if (denoiser === "hush") {
      const next: Denoiser = (await enhancedNoiseSuppressionAvailable()) ? "rnnoise" : "none";
      return createMicPipeline(stream, settings, next, null, undefined, signal);
    }
    if (denoiser === "rnnoise") {
      return createMicPipeline(stream, settings, "none", null, undefined, signal);
    }
    return NO_PIPELINE(stream);
  }
}

function releaseTracks(stream: MediaStream): void {
  for (const track of stream.getTracks()) {
    track.stop();
  }
}

async function assemble(
  context: AudioContext,
  stream: MediaStream,
  settings: VoiceDeviceSettings,
  requested: Denoiser,
  hush: HushAssets | null,
  onDenoiserFailed: () => void,
  signal: AbortSignal | undefined,
): Promise<BuiltPipeline> {
  const lib = await rejectOnAbort(suppressor(), signal);
  const denoiser = await buildDenoiser(context, requested, hush, onDenoiserFailed, signal);
  const source = context.createMediaStreamSource(stream);
  const gain = context.createGain();
  gain.gain.value = settings.inputVolume;
  const destination = context.createMediaStreamDestination();
  gain.connect(destination);

  let gate: GateNode | null = null;
  let threshold = settings.noiseGateThreshold;
  const wire = () => {
    gate?.disconnect();
    denoiser?.node.disconnect();
    source.disconnect();
    gate = buildGate(lib, context, threshold);
    const head = denoiser?.node ?? gate ?? gain;
    source.connect(head);
    if (denoiser !== null) {
      denoiser.node.connect(gate ?? gain);
    }
    gate?.connect(gain);
  };
  wire();

  return {
    stream: destination.stream,
    enhanced: denoiser !== null,
    denoiser: denoiser === null ? "none" : requested,
    setSettings(next) {
      gain.gain.setTargetAtTime(next.inputVolume, context.currentTime, 0.02);
      if (next.noiseGateThreshold !== threshold) {
        threshold = next.noiseGateThreshold;
        wire();
      }
    },
    stop() {
      gate?.disconnect();
      denoiser?.destroy();
      denoiser?.node.disconnect();
      source.disconnect();
      gain.disconnect();
      releaseTracks(stream);
      void context.close().catch(() => undefined);
    },
  };
}

/**
 * Opens the microphone and builds its processing chain. A learned denoiser is
 * only requested (and the browser's own suppression only switched off) after it
 * has proved it can run here. Voice isolation falls back to RNNoise, and then to
 * the browser's suppression, rather than leave the voice unprocessed.
 *
 * If Hush breaks after it has started, its output goes silent and
 * `onDenoiserFailed` is called: the caller should open the microphone again,
 * which then skips Hush for the rest of the session.
 *
 * Aborting `signal` (or `isCurrent` turning false) cancels the open at once: a
 * Hush start in progress is abandoned without being held against Hush, and any
 * capture already open is stopped.
 */
export async function openMicPipeline(
  settings: VoiceDeviceSettings,
  onDenoiserFailed: () => void = () => undefined,
  isCurrent: () => boolean = () => true,
  signal?: AbortSignal,
): Promise<MicPipeline> {
  const superseded = () => signal?.aborted === true || !isCurrent();
  const level = noiseSuppressionLevel(settings);
  const { denoiser, hush, prepared } = await chooseDenoiser(level);
  if (superseded()) {
    throw new Error(SUPERSEDED);
  }
  const { watch, unwatch } = abortWatcher(signal);
  try {
    const raw = await captureMic(settings, denoiser !== "none", superseded, watch);
    const pipeline = await createMicPipeline(
      raw,
      settings,
      denoiser,
      hush,
      onDenoiserFailed,
      signal,
    );
    if (denoiser !== "none" && pipeline.denoiser === "none") {
      // The denoiser failed to start after the browser's own suppression was
      // switched off for it. Reopen the microphone with that suppression back on
      // rather than send a raw, unfiltered voice.
      pipeline.stop();
      // A pipeline that never started has a no-op `stop`, so release the first
      // capture explicitly before reopening.
      releaseTracks(raw);
      return describePipeline(
        await reopenWithBrowserSuppression(settings, superseded, watch, signal),
        settings,
        level,
        prepared,
      );
    }
    if (signal?.aborted === true) {
      pipeline.stop();
      throw new Error(SUPERSEDED);
    }
    return describePipeline(pipeline, settings, level, prepared);
  } finally {
    // An abort after this point must not touch an installed pipeline.
    unwatch();
  }
}

/** Opens the microphone again with only the browser's own suppression. */
async function reopenWithBrowserSuppression(
  settings: VoiceDeviceSettings,
  superseded: () => boolean,
  watch: (stream: MediaStream) => void,
  signal: AbortSignal | undefined,
): Promise<BuiltPipeline> {
  if (superseded()) {
    throw new Error(SUPERSEDED);
  }
  const plain = await captureMic(settings, false, superseded, watch);
  return createMicPipeline(plain, settings, "none", null, undefined, signal);
}

/**
 * Opens a microphone capture, with the browser's own processing off when
 * `enhanced`. Released at once if the open was superseded meanwhile.
 */
async function captureMic(
  settings: VoiceDeviceSettings,
  enhanced: boolean,
  superseded: () => boolean,
  watch: (stream: MediaStream) => void,
): Promise<MediaStream> {
  const stream = await acquireUserMedia({ settings, withVideo: false, enhanced });
  watch(stream);
  if (superseded()) {
    releaseTracks(stream);
    throw new Error(SUPERSEDED);
  }
  return stream;
}

/**
 * Picks the denoiser to try: Hush when Voice isolation is asked for and its
 * assets are ready, else RNNoise when it can run, else none.
 */
async function chooseDenoiser(level: NoiseSuppressionLevel): Promise<{
  denoiser: Denoiser;
  hush: HushAssets | null;
  prepared: PreparedHush | null;
}> {
  let prepared: PreparedHush | null = null;
  if (level === "voiceIsolation") {
    prepared = await prepareHush();
    if (prepared.assets !== null) {
      return { denoiser: "hush", hush: prepared.assets, prepared };
    }
  }
  if (
    (level === "voiceIsolation" || level === "enhanced") &&
    (await enhancedNoiseSuppressionAvailable())
  ) {
    return { denoiser: "rnnoise", hush: null, prepared };
  }
  return { denoiser: "none", hush: null, prepared };
}

/**
 * Stops a capture the moment `signal` aborts, even while later steps are still
 * awaiting something slow. `unwatch` removes every listener added.
 */
function abortWatcher(signal: AbortSignal | undefined): {
  watch: (stream: MediaStream) => void;
  unwatch: () => void;
} {
  const stopOnAbort: (() => void)[] = [];
  const watch = (stream: MediaStream) => {
    if (signal === undefined) {
      return;
    }
    if (signal.aborted) {
      releaseTracks(stream);
      return;
    }
    const onAbort = () => releaseTracks(stream);
    signal.addEventListener("abort", onAbort, { once: true });
    stopOnAbort.push(() => signal.removeEventListener("abort", onAbort));
  };
  const unwatch = () => {
    for (const remove of stopOnAbort) {
      remove();
    }
  };
  return { watch, unwatch };
}

/**
 * Adds what the person is told: the level that runs (the capture used the
 * browser's own suppression only when no denoiser took over) and, when it is
 * below what was asked for, why.
 */
function describePipeline(
  pipeline: BuiltPipeline,
  settings: VoiceDeviceSettings,
  requested: NoiseSuppressionLevel,
  prepared: PreparedHush | null,
): MicPipeline {
  const level: NoiseSuppressionLevel =
    pipeline.denoiser === "hush"
      ? "voiceIsolation"
      : pipeline.denoiser === "rnnoise"
        ? "enhanced"
        : settings.noiseSuppression
          ? "standard"
          : "off";
  let fallback: MicFallback | null = null;
  if (requested === "voiceIsolation" && pipeline.denoiser !== "hush") {
    const tried = prepared !== null && (prepared.assets !== null || prepared.failed);
    fallback = tried
      ? "failed"
      : prepared?.skipped === "model-missing"
        ? "model-missing"
        : "unavailable";
  } else if (requested === "enhanced" && pipeline.denoiser === "none") {
    fallback = "unavailable";
  }
  return {
    ...pipeline,
    level,
    fallback,
    voiceIsolationFailed: fallback === "failed",
    // Only a runtime that failed to load comes back by itself.
    voiceIsolationRetrying:
      fallback === "failed" && !hushBroken && hushPrepareFailedAt !== null && hushPrepareRetryable,
  };
}
