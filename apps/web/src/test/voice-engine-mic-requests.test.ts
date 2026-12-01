import {
  DEFAULT_VOICE_SETTINGS,
  type VoiceDeviceSettings,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VoiceEngine } from "../lib/voice/call-engine";

/**
 * Microphone opens can finish out of order. Only the latest request may be
 * installed, and the processing key must describe the settings that pipeline
 * was actually opened with.
 */
const mock = vi.hoisted(() => {
  interface Open {
    settings: { voiceIsolation: boolean; autoGainControl: boolean };
    onFailed: () => void;
    isCurrent: () => boolean;
    signal: AbortSignal;
    resolve: (pipeline: unknown) => void;
    reject: (error: unknown) => void;
  }
  return {
    opens: [] as Open[],
    available: new Set<() => void>(),
    stops: [] as string[],
    setSettings: vi.fn(),
  };
});

function fakePipeline(
  id: string,
  voiceIsolationFailed = false,
  extra: { denoiser?: string; level?: string; voiceIsolationRetrying?: boolean } = {},
) {
  const track = { kind: "audio", enabled: true, getSettings: () => ({}), stop: vi.fn() };
  return {
    id,
    stream: { id, getAudioTracks: () => [track], getTracks: () => [track] },
    enhanced: false,
    denoiser: extra.denoiser ?? "none",
    level: extra.level ?? "standard",
    fallback: voiceIsolationFailed ? "failed" : null,
    voiceIsolationFailed,
    voiceIsolationRetrying: extra.voiceIsolationRetrying ?? false,
    setSettings: (settings: unknown) => mock.setSettings(id, settings),
    stop: () => {
      mock.stops.push(id);
    },
  };
}

vi.mock("../lib/voice/mic-pipeline", () => ({
  openMicPipeline: (
    settings: { voiceIsolation: boolean; autoGainControl: boolean },
    onFailed: () => void,
    isCurrent: () => boolean,
    signal: AbortSignal,
  ) =>
    new Promise((resolve, reject) => {
      mock.opens.push({ settings, onFailed, isCurrent, signal, resolve, reject });
    }),
  subscribeVoiceIsolationAvailable: (listener: () => void) => {
    mock.available.add(listener);
    return () => mock.available.delete(listener);
  },
  micProcessingKey: (settings: { voiceIsolation: boolean; autoGainControl: boolean }) =>
    `${settings.voiceIsolation}:${settings.autoGainControl}`,
}));

vi.mock("../lib/voice/media", () => ({
  createLevelMeter: () => () => {},
  applySinkId: async () => {},
}));

vi.mock("../lib/voice/peer-mesh", () => ({
  DEFAULT_ICE: [],
  PeerMesh: class {
    readonly remoteStreams = new Map();
    readonly remoteSpeaking = new Set<string>();
    reset(): void {}
    reconcile(): void {}
    async handleSignals(): Promise<void> {}
    async refreshVideo(): Promise<void> {}
    async applyAudioTrack(): Promise<void> {}
    async collectStats(): Promise<Map<string, unknown>> {
      return new Map();
    }
  },
}));

async function settle(): Promise<void> {
  for (let turn = 0; turn < 6; turn += 1) {
    await Promise.resolve();
  }
}

function fakePort(): VoicePort {
  return {
    joinCall: vi.fn(async () => null),
    leaveCall: vi.fn(async () => null),
    endCall: vi.fn(async () => null),
    declineCall: vi.fn(async () => null),
    updateParticipant: vi.fn(async () => null),
    callHeartbeat: vi.fn(async () => null),
    sendSignal: vi.fn(async () => null),
    ackSignals: vi.fn(async () => null),
    startCall: vi.fn(async () => ({ callId: "call-1", created: true })),
  } as unknown as VoicePort;
}

function fakeSubscriptions(): VoiceSubscriptions {
  return {
    watchCall: () => () => {},
    watchCallById: () => () => {},
    watchSignals: () => () => {},
    watchIncoming: () => () => {},
    watchActiveCalls: () => () => {},
  };
}

async function joinedEngine(getSettings: () => VoiceDeviceSettings): Promise<VoiceEngine> {
  const engine = new VoiceEngine({
    port: fakePort(),
    subscriptions: fakeSubscriptions(),
    userId: "me",
    clientId: "client-a",
    getSettings,
  });
  const joined = engine.joinCall("call-1");
  await settle();
  mock.opens[0]?.resolve(fakePipeline("first"));
  await joined;
  await settle();
  return engine;
}

describe("microphone open requests", () => {
  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
    mock.setSettings.mockClear();
  });

  it("releases a stale open that finishes late and records the winner's own settings", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    expect(mock.opens).toHaveLength(1);

    // Two quick changes: the older open is slow, the newer one is fast.
    const slow: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const fast: VoiceDeviceSettings = {
      ...DEFAULT_VOICE_SETTINGS,
      voiceIsolation: true,
      autoGainControl: false,
    };
    settings = slow;
    const first = engine.applySettings(slow);
    await settle();
    settings = fast;
    const second = engine.applySettings(fast);
    await settle();
    expect(mock.opens).toHaveLength(3);

    mock.opens[2]?.resolve(fakePipeline("newer"));
    await second;
    mock.opens[1]?.resolve(fakePipeline("older"));
    await first;
    await settle();

    expect(mock.stops).toContain("older");
    expect(mock.stops).not.toContain("newer");
    const stream = engine.getSnapshot().micStream as unknown as { id: string };
    expect(stream.id).toBe("newer");

    // The recorded key matches the winner, so the same settings do not reopen.
    await engine.applySettings(fast);
    await settle();
    expect(mock.opens).toHaveLength(3);
    engine.dispose();
  });

  it("shows a mid-call Voice isolation failure and publishes the replacement mic", async () => {
    const engine = await joinedEngine(() => DEFAULT_VOICE_SETTINGS);
    const listener = vi.fn();
    engine.subscribe(listener);

    mock.opens[0]?.onFailed();
    await settle();
    expect(engine.getSnapshot().error).toMatch(/Voice isolation stopped working/);
    expect(mock.opens).toHaveLength(2);

    listener.mockClear();
    mock.opens[1]?.resolve(fakePipeline("fallback"));
    await settle();
    expect(listener).toHaveBeenCalled();
    const stream = engine.getSnapshot().micStream as unknown as { id: string };
    expect(stream.id).toBe("fallback");
    engine.dispose();
  });

  it("reopens when a setting is reverted while an open is pending", async () => {
    const isolation: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    let settings = isolation;
    const engine = await joinedEngine(() => settings);
    // The first open was for Voice isolation; pick Off, then Voice isolation again.
    settings = DEFAULT_VOICE_SETTINGS;
    const off = engine.applySettings(settings);
    await settle();
    settings = isolation;
    const back = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);

    mock.opens[2]?.resolve(fakePipeline("back"));
    await back;
    mock.opens[1]?.resolve(fakePipeline("off"));
    await off;
    await settle();
    const stream = engine.getSnapshot().micStream as unknown as { id: string };
    expect(stream.id).toBe("back");
    expect(mock.stops).toContain("off");
    engine.dispose();
  });

  it("reopens when a setting changes while the first open is still pending", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => settings,
    });
    const joined = engine.joinCall("call-1");
    await settle();
    expect(mock.opens).toHaveLength(1);

    settings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const applied = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    // The first open is now superseded, so it must not prompt for the mic.
    expect(mock.opens[0]?.isCurrent()).toBe(false);
    expect(mock.opens[1]?.isCurrent()).toBe(true);

    mock.opens[1]?.resolve(fakePipeline("current"));
    await applied;
    mock.opens[0]?.resolve(fakePipeline("stale"));
    await joined;
    await settle();
    const stream = engine.getSnapshot().micStream as unknown as { id: string };
    expect(stream.id).toBe("current");
    expect(mock.stops).toContain("stale");
    engine.dispose();
  });

  it("does not let an older applySettings undo a newer one", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    const older: VoiceDeviceSettings = {
      ...DEFAULT_VOICE_SETTINGS,
      voiceIsolation: true,
      pushToTalk: false,
    };
    const newer: VoiceDeviceSettings = { ...older, autoGainControl: false, pushToTalk: true };
    settings = older;
    const first = engine.applySettings(older);
    await settle();
    settings = newer;
    const second = engine.applySettings(newer);
    await settle();

    mock.opens[2]?.resolve(fakePipeline("newer"));
    await second;
    mock.opens[1]?.resolve(fakePipeline("older"));
    await first;
    await settle();
    expect((engine as unknown as { pushToTalk: boolean }).pushToTalk).toBe(true);
    engine.dispose();
  });

  it("gives a newly opened pipeline the latest volume and gate settings", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    const next: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    settings = next;
    const applied = engine.applySettings(next);
    await settle();
    // Volume moves while the microphone is opening.
    settings = { ...next, inputVolume: 1.5 };
    mock.opens[1]?.resolve(fakePipeline("fresh"));
    await applied;
    expect(mock.setSettings).toHaveBeenCalledWith(
      "fresh",
      expect.objectContaining({ inputVolume: 1.5 }),
    );
    engine.dispose();
  });

  it("applies settings changed while the first open was pending", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => settings,
    });
    const joined = engine.joinCall("call-1");
    await settle();
    settings = { ...DEFAULT_VOICE_SETTINGS, inputVolume: 1.4 };
    mock.opens[0]?.resolve(fakePipeline("first"));
    await joined;
    await settle();
    expect(mock.setSettings).toHaveBeenCalledWith(
      "first",
      expect.objectContaining({ inputVolume: 1.4 }),
    );
    engine.dispose();
  });

  it("recovers when a replacement open fails while the first is still pending", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => settings,
    });
    const joined = engine.joinCall("call-1");
    await settle();

    // Pick a device that is unavailable: it supersedes the first open, then fails.
    settings = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "unplugged" };
    const bad = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await bad;

    // The same choice is not retried, but a working one is.
    await engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    settings = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "working" };
    const good = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);

    mock.opens[2]?.resolve(fakePipeline("working"));
    await good;
    mock.opens[0]?.resolve(fakePipeline("stale"));
    await joined;
    await settle();
    const stream = engine.getSnapshot().micStream as unknown as { id: string };
    expect(stream.id).toBe("working");
    engine.dispose();
  });

  it("reports the mute state at the time the join finishes, not the one it began with", async () => {
    const port = fakePort();
    const engine = new VoiceEngine({
      port,
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => ({ ...DEFAULT_VOICE_SETTINGS, joinMuted: true }),
    });
    const joined = engine.joinCall("call-1");
    await settle();
    await engine.setMuted(false);
    mock.opens[0]?.resolve(fakePipeline("first"));
    await joined;
    await settle();
    const states = vi
      .mocked(port.updateParticipant)
      .mock.calls.map(([args]) => (args as { muted?: boolean }).muted)
      .filter((muted) => muted !== undefined);
    expect(states.at(-1)).toBe(false);
    engine.dispose();
  });

  it("tells the person when Voice isolation could not start", async () => {
    const engine = await joinedEngine(() => DEFAULT_VOICE_SETTINGS);
    expect(engine.getSnapshot().error).toBeNull();
    const next: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const applied = engine.applySettings(next);
    await settle();
    mock.opens[1]?.resolve(fakePipeline("fallback", true));
    await applied;
    expect(engine.getSnapshot().error).toMatch(/Voice isolation could not start/);
    engine.dispose();
  });

  it("tells the person when the first open could not start Voice isolation", async () => {
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => DEFAULT_VOICE_SETTINGS,
    });
    const joined = engine.joinCall("call-1");
    await settle();
    mock.opens[0]?.resolve(fakePipeline("first", true));
    await joined;
    await settle();
    expect(engine.getSnapshot().error).toMatch(/Voice isolation could not start/);
    engine.dispose();
  });

  it("shows the Voice isolation notice once per engine", async () => {
    const engine = await joinedEngine(() => DEFAULT_VOICE_SETTINGS);
    const first: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const applied = engine.applySettings(first);
    await settle();
    mock.opens[1]?.resolve(fakePipeline("fallback", true));
    await applied;
    expect(engine.getSnapshot().error).toMatch(/Reload the page to try again/);

    engine.setError(null);
    const second: VoiceDeviceSettings = { ...first, autoGainControl: false };
    const again = engine.applySettings(second);
    await settle();
    mock.opens[2]?.resolve(fakePipeline("fallback-2", true));
    await again;
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });

  it("reopens for a new device after a failed reopen left the old stream", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    // A switch that fails leaves the old stream in place.
    settings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const bad = engine.applySettings(settings);
    await settle();
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await bad;
    expect(engine.getSnapshot().micStream).not.toBeNull();

    // The same choice is not retried; a different one is.
    await engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    settings = { ...settings, autoGainControl: false };
    const applied = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.resolve(fakePipeline("other"));
    await applied;

    // The success cleared the failure, so the same choice does not reopen.
    await engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);
    engine.dispose();
  });

  it("uses the notice that says Voice isolation will switch over when only its files failed to load", async () => {
    const engine = await joinedEngine(() => DEFAULT_VOICE_SETTINGS);
    const next: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const applied = engine.applySettings(next);
    await settle();
    mock.opens[1]?.resolve(fakePipeline("fallback", true, { voiceIsolationRetrying: true }));
    await applied;
    expect(engine.getSnapshot().error).toMatch(/could not start yet.*switch over when it is ready/);
    engine.dispose();
  });
});

describe("cancelling a microphone request", () => {
  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
  });

  it("aborts the open as soon as the call is left, and a newer request aborts the older", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => settings,
    });
    void engine.joinCall("call-1");
    await settle();
    settings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    void engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    expect(mock.opens[0]?.signal.aborted).toBe(true);
    expect(mock.opens[1]?.signal.aborted).toBe(false);

    await engine.leave();
    expect(mock.opens[1]?.signal.aborted).toBe(true);
    engine.dispose();
  });
});

describe("a Hush crash followed by a failed reopen", () => {
  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  async function crashed(getSettings: () => VoiceDeviceSettings = () => DEFAULT_VOICE_SETTINGS) {
    const engine = await joinedEngine(getSettings);
    mock.opens[0]?.onFailed();
    await settle();
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await settle();
    return engine;
  }

  it("releases the silent pipeline and reports the microphone as unavailable", async () => {
    const engine = await crashed();
    expect(mock.stops).toContain("first");
    const snapshot = engine.getSnapshot();
    expect(snapshot.micStream).toBeNull();
    expect(snapshot.mediaError).not.toBeNull();
    expect(snapshot.micProcessing).toBeNull();
    expect(snapshot.transmitting).toBe(false);
    engine.dispose();
  });

  it("retries after 2 s, 5 s and 15 s, and installs the mic that opens", async () => {
    const engine = await crashed();
    expect(mock.opens).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.reject(new Error("busy"));
    await settle();
    await vi.advanceTimersByTimeAsync(4_999);
    expect(mock.opens).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1);
    expect(mock.opens).toHaveLength(4);
    mock.opens[3]?.reject(new Error("busy"));
    await settle();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(mock.opens).toHaveLength(5);
    mock.opens[4]?.resolve(fakePipeline("retry"));
    await settle();
    const snapshot = engine.getSnapshot();
    expect((snapshot.micStream as unknown as { id: string }).id).toBe("retry");
    expect(snapshot.mediaError).toBeNull();
    engine.dispose();
  });

  it("gives up after three retries", async () => {
    const engine = await crashed();
    for (const [index, delay] of [2_000, 5_000, 15_000].entries()) {
      await vi.advanceTimersByTimeAsync(delay);
      expect(mock.opens).toHaveLength(3 + index);
      mock.opens[2 + index]?.reject(new Error("busy"));
      await settle();
    }
    await vi.advanceTimersByTimeAsync(120_000);
    expect(mock.opens).toHaveLength(5);
    engine.dispose();
  });

  it("cancels the retries when the call is left", async () => {
    const engine = await crashed();
    await engine.leave();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(mock.opens).toHaveLength(2);
    engine.dispose();
  });

  it("cancels the retries when a newer request starts, and a settings change reopens", async () => {
    const engine = await crashed();
    // Nothing is stored for the failed attempt, so the same settings reopen it.
    void engine.applySettings(DEFAULT_VOICE_SETTINGS);
    await settle();
    expect(mock.opens).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.resolve(fakePipeline("again"));
    await settle();
    expect((engine.getSnapshot().micStream as unknown as { id: string }).id).toBe("again");
    engine.dispose();
  });

  it("releases a crashed pipeline when its reopen is superseded and the newer open fails", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    mock.opens[0]?.onFailed();
    await settle();
    expect(mock.opens).toHaveLength(2);

    settings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    void engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.reject(new Error("Requested device not found"));
    await settle();

    expect(mock.stops).toContain("first");
    const snapshot = engine.getSnapshot();
    expect(snapshot.micStream).toBeNull();
    expect(snapshot.mediaError).not.toBeNull();
    expect(snapshot.micProcessing).toBeNull();
    expect(snapshot.transmitting).toBe(false);

    await vi.advanceTimersByTimeAsync(2_000);
    expect(mock.opens).toHaveLength(4);
    mock.opens[3]?.resolve(fakePipeline("retry"));
    await settle();
    expect((engine.getSnapshot().micStream as unknown as { id: string }).id).toBe("retry");
    expect(engine.getSnapshot().mediaError).toBeNull();
    engine.dispose();
  });

  it("treats a later plain failure as an ordinary one once the crash retries ran out", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await crashed(() => settings);
    for (const [index, delay] of [2_000, 5_000, 15_000].entries()) {
      await vi.advanceTimersByTimeAsync(delay);
      mock.opens[2 + index]?.reject(new Error("busy"));
      await settle();
    }
    expect(mock.opens).toHaveLength(5);

    settings = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "unplugged" };
    const bad = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(6);
    mock.opens[5]?.reject(new Error("Requested device not found"));
    await bad;
    await settle();
    expect(
      (engine as unknown as { micFailedTarget: string | null }).micFailedTarget,
    ).not.toBeNull();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(mock.opens).toHaveLength(6);
    engine.dispose();
  });

  it("clears the error shown for a failed crash reopen once a retry installs", async () => {
    const engine = await crashed();
    expect(engine.getSnapshot().error).toBe("Requested device not found");
    await vi.advanceTimersByTimeAsync(2_000);
    mock.opens[2]?.resolve(fakePipeline("retry"));
    await settle();
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });
});

describe("what the microphone is running", () => {
  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
  });

  it("is null without a microphone and follows the installed pipeline", async () => {
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => DEFAULT_VOICE_SETTINGS,
    });
    expect(engine.getSnapshot().micProcessing).toBeNull();
    const joined = engine.joinCall("call-1");
    await settle();
    mock.opens[0]?.resolve(fakePipeline("first", true, { level: "enhanced" }));
    await joined;
    expect(engine.getSnapshot().micProcessing).toEqual({
      active: "enhanced",
      fallback: "failed",
      stale: false,
    });
    engine.dispose();
  });

  it("is stale when a reopen for new settings failed, and not while it is pending", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };
    const applied = engine.applySettings(settings);
    await settle();
    expect(engine.getSnapshot().micProcessing?.stale).toBe(false);
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await applied;
    expect(engine.getSnapshot().micProcessing).toEqual({
      active: "standard",
      fallback: null,
      stale: true,
    });

    // Going back to the settings the mic was opened for clears it.
    settings = DEFAULT_VOICE_SETTINGS;
    const back = engine.applySettings(settings);
    await settle();
    mock.opens[2]?.resolve(fakePipeline("back"));
    await back;
    expect(engine.getSnapshot().micProcessing?.stale).toBe(false);
    engine.dispose();
  });
});

describe("Voice isolation becoming available during a call", () => {
  const ISOLATION: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };

  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
  });

  const notify = () => {
    for (const listener of [...mock.available]) {
      listener();
    }
  };

  it("reopens the microphone when Voice isolation is chosen and a lower level runs", async () => {
    const engine = await joinedEngine(() => ISOLATION);
    notify();
    await settle();
    expect(mock.opens).toHaveLength(2);
    // The reopen is pending, so another notification does not start a second one.
    notify();
    await settle();
    expect(mock.opens).toHaveLength(2);
    engine.dispose();
  });

  it("does nothing when Hush already runs, another level is chosen, or there is no call", async () => {
    const engine = new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings: () => ISOLATION,
    });
    notify();
    await settle();
    expect(mock.opens).toHaveLength(0);
    const joined = engine.joinCall("call-1");
    await settle();
    mock.opens[0]?.resolve(
      fakePipeline("hush", false, { denoiser: "hush", level: "voiceIsolation" }),
    );
    await joined;
    notify();
    await settle();
    expect(mock.opens).toHaveLength(1);
    engine.dispose();

    mock.opens.length = 0;
    const other = await joinedEngine(() => DEFAULT_VOICE_SETTINGS);
    mock.opens.length = 0;
    notify();
    await settle();
    expect(mock.opens).toHaveLength(0);
    other.dispose();
  });

  it("stops listening when disposed", async () => {
    const engine = await joinedEngine(() => ISOLATION);
    expect(mock.available.size).toBe(1);
    engine.dispose();
    expect(mock.available.size).toBe(0);
  });
});

describe("microphone open bookkeeping", () => {
  const ISOLATION: VoiceDeviceSettings = { ...DEFAULT_VOICE_SETTINGS, voiceIsolation: true };

  beforeEach(() => {
    mock.opens.length = 0;
    mock.stops.length = 0;
    mock.available.clear();
  });

  function newEngine(getSettings: () => VoiceDeviceSettings): VoiceEngine {
    return new VoiceEngine({
      port: fakePort(),
      subscriptions: fakeSubscriptions(),
      userId: "me",
      clientId: "client-a",
      getSettings,
    });
  }

  it("rechecks Voice isolation after a pending open installs a lower level", async () => {
    const engine = newEngine(() => ISOLATION);
    const joined = engine.joinCall("call-1");
    await settle();
    for (const listener of [...mock.available]) {
      listener();
    }
    await settle();
    expect(mock.opens).toHaveLength(1);

    mock.opens[0]?.resolve(
      fakePipeline("rnnoise", true, { denoiser: "rnnoise", level: "enhanced" }),
    );
    await joined;
    await settle();
    expect(mock.opens).toHaveLength(2);
    mock.opens[1]?.resolve(
      fakePipeline("hush", false, { denoiser: "hush", level: "voiceIsolation" }),
    );
    await settle();
    expect((engine.getSnapshot().micStream as unknown as { id: string }).id).toBe("hush");
    engine.dispose();
  });

  it("rechecks Voice isolation after a pending switch fails and the old fallback stays", async () => {
    let settings: VoiceDeviceSettings = ISOLATION;
    const engine = await joinedEngine(() => settings);
    // Switching to something else is pending when Voice isolation becomes available.
    settings = { ...ISOLATION, autoGainControl: false };
    const pending = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(2);
    for (const listener of [...mock.available]) {
      listener();
    }
    await settle();
    expect(mock.opens).toHaveLength(2);

    mock.opens[1]?.reject(new Error("Requested device not found"));
    await pending;
    await settle();
    // The old non-Hush pipeline is still in use, so the recheck reopens once.
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.reject(new Error("Requested device not found"));
    await settle();
    expect(mock.opens).toHaveLength(3);
    engine.dispose();
  });

  it("replaces the switch-over notice when the failure turns permanent", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = ISOLATION;
    const first = engine.applySettings(settings);
    await settle();
    mock.opens[1]?.resolve(fakePipeline("fallback", true, { voiceIsolationRetrying: true }));
    await first;
    expect(engine.getSnapshot().error).toMatch(/switch over when it is ready/);

    // The runtime recovered, but the worklet failed to start.
    for (const listener of [...mock.available]) {
      listener();
    }
    await settle();
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.resolve(fakePipeline("fallback-2", true));
    await settle();
    expect(engine.getSnapshot().error).toMatch(/Reload the page to try again/);
    engine.dispose();
  });

  it("clears the reload notice once Voice isolation installs after all", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = ISOLATION;
    const pending = engine.applySettings(settings);
    await settle();
    // The runtime recovers while the fallback open is still pending.
    for (const listener of [...mock.available]) {
      listener();
    }
    mock.opens[1]?.resolve(fakePipeline("fallback", true));
    await pending;
    expect(engine.getSnapshot().error).toMatch(/Reload the page to try again/);
    // The queued recheck reopens, and this time Voice isolation runs.
    await settle();
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.resolve(
      fakePipeline("hush", false, { denoiser: "hush", level: "voiceIsolation" }),
    );
    await settle();
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });

  it("clears the error from a failed input switch once a later one installs", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "unplugged", autoGainControl: false };
    const bad = engine.applySettings(settings);
    await settle();
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await bad;
    expect(engine.getSnapshot().error).toBe("Requested device not found");

    settings = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "working" };
    const good = engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);
    mock.opens[2]?.resolve(fakePipeline("working"));
    await good;
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });

  it("publishes the snapshot when a reopen starts, so it is no longer stale", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = ISOLATION;
    const failed = engine.applySettings(settings);
    await settle();
    mock.opens[1]?.reject(new Error("Requested device not found"));
    await failed;
    expect(engine.getSnapshot().micProcessing?.stale).toBe(true);

    const seen: (boolean | undefined)[] = [];
    engine.subscribe(() => seen.push(engine.getSnapshot().micProcessing?.stale));
    settings = { ...DEFAULT_VOICE_SETTINGS, enhancedNoiseSuppression: true };
    void engine.applySettings(settings);
    await settle();
    expect(mock.opens).toHaveLength(3);
    expect(seen[0]).toBe(false);
    engine.dispose();
  });

  it("clears the switch-over notice when another level is chosen", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = ISOLATION;
    const isolation = engine.applySettings(settings);
    await settle();
    // Voice isolation cannot start yet, so a lower level runs.
    mock.opens[1]?.resolve(fakePipeline("fallback", true, { voiceIsolationRetrying: true }));
    await isolation;
    expect(engine.getSnapshot().error).toMatch(/switch over when it is ready/);

    settings = DEFAULT_VOICE_SETTINGS;
    const other = engine.applySettings(settings);
    await settle();
    mock.opens.at(-1)?.resolve(fakePipeline("standard"));
    await other;
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });

  it("clears the reload notice when another level is chosen", async () => {
    let settings: VoiceDeviceSettings = DEFAULT_VOICE_SETTINGS;
    const engine = await joinedEngine(() => settings);
    settings = ISOLATION;
    const isolation = engine.applySettings(settings);
    await settle();
    mock.opens[1]?.resolve(fakePipeline("fallback", true));
    await isolation;
    expect(engine.getSnapshot().error).toMatch(/Reload the page to try again/);

    settings = DEFAULT_VOICE_SETTINGS;
    const other = engine.applySettings(settings);
    await settle();
    mock.opens.at(-1)?.resolve(fakePipeline("standard"));
    await other;
    expect(engine.getSnapshot().error).toBeNull();
    engine.dispose();
  });
});
