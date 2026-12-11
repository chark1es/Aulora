import {
  type CallView,
  DEFAULT_FEATURE_FLAGS,
  DEFAULT_STUN_SERVERS,
  DEFAULT_VOICE_SETTINGS,
  type FeatureFlags,
  type SfuAccess,
  type TurnCredentials,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { VoiceEngine } from "../lib/voice/call-engine";

/**
 * Engine-level guards around the streaming-server hand-over and the relay
 * credential: the mesh and the SFU client are mocked so each test controls
 * exactly when the backend and the SFU answer.
 */
const mock = vi.hoisted(() => {
  const track = {
    kind: "audio",
    enabled: true,
    getSettings: () => ({ deviceId: "mic" }),
    stop: () => {
      devices.trackStops += 1;
    },
  };
  // What the fake microphone and camera did, and gates that hold them "opening".
  const devices = {
    trackStops: 0,
    pipelineStops: 0,
    micGate: null as Promise<void> | null,
    cameraGate: null as Promise<void> | null,
    cameraOpen: false,
  };
  return {
    devices,
    track,
    stream: { getAudioTracks: () => [track], getTracks: () => [track] },
    meshAudio: [] as unknown[],
    remoteAudio: [] as boolean[],
    /** The engine handed each mesh this host; it supplies new peers' ICE servers. */
    meshHosts: [] as { getIceServers(): readonly RTCIceServer[] }[],
    sfu: {
      connect: vi.fn(),
      setMic: vi.fn(async (_track: unknown) => {}),
      setCamera: vi.fn(async (_track: unknown) => {}),
      disconnect: vi.fn(async () => {}),
    },
  };
});

vi.mock("../lib/voice/mic-pipeline", () => ({
  openMicPipeline: async () => {
    if (mock.devices.micGate !== null) {
      await mock.devices.micGate;
    }
    return {
      stream: mock.stream,
      enhanced: false,
      setSettings: () => {},
      stop: () => {
        mock.devices.pipelineStops += 1;
      },
    };
  },
  micProcessingKey: () => "processing",
  subscribeVoiceIsolationAvailable: () => () => {},
}));

vi.mock("../lib/voice/local-camera", () => ({
  LocalCamera: class {
    readonly track = { kind: "video", stop: () => {} };
    get isOpen(): boolean {
      return mock.devices.cameraOpen;
    }
    async open(): Promise<void> {
      if (mock.devices.cameraGate !== null) {
        await mock.devices.cameraGate;
      }
      mock.devices.cameraOpen = true;
    }
    close(): void {
      mock.devices.cameraOpen = false;
    }
    async sync(): Promise<boolean> {
      return false;
    }
  },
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
    constructor(host: { getIceServers(): readonly RTCIceServer[] }) {
      mock.meshHosts.push(host);
    }
    reset(): void {}
    reconcile(): void {}
    setRemoteAudioEnabled(enabled: boolean): void {
      mock.remoteAudio.push(enabled);
    }
    async handleSignals(): Promise<void> {}
    async refreshVideo(): Promise<void> {}
    async applyAudioTrack(track: unknown): Promise<void> {
      mock.meshAudio.push(track);
    }
    async collectStats(): Promise<Map<string, unknown>> {
      return new Map();
    }
  },
}));

vi.mock("../lib/voice/sfu-call", () => ({
  SfuCall: class {
    readonly mediaStreams = new Map();
    connect = mock.sfu.connect;
    setMic = mock.sfu.setMic;
    setCamera = mock.sfu.setCamera;
    disconnect = mock.sfu.disconnect;
    attachVideo(): boolean {
      return false;
    }
  },
}));

beforeEach(() => {
  mock.devices.trackStops = 0;
  mock.devices.pipelineStops = 0;
  mock.devices.micGate = null;
  mock.devices.cameraGate = null;
  mock.devices.cameraOpen = false;
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

async function settle(): Promise<void> {
  for (let turn = 0; turn < 12; turn += 1) {
    await Promise.resolve();
  }
}

const ACCESS: SfuAccess = { url: "wss://sfu.test", token: "t", canPublish: true };

const RELAY: TurnCredentials = {
  urls: ["turn:relay.test:3478"],
  username: "u",
  credential: "c",
  ttlSeconds: 3600,
  expiresAt: 4_000_000_000,
};

/** A call large enough, and capable enough, to move onto the streaming server. */
function bigCall(status: string = "active"): CallView {
  const participants = ["me", "a", "b", "c", "d"].map((userId, index) => ({
    userId,
    muted: false,
    deafened: false,
    video: false,
    sharingScreen: false,
    sfu: true,
    sfuCall: true,
    joinedAt: index,
    clientId: userId === "me" ? "client-a" : null,
    session: 1,
    speaking: false,
    audioLevel: 0,
    connection: "connected",
  }));
  return {
    id: "call-1",
    channelId: "channel-1",
    kind: "voice",
    status,
    initiatorId: "me",
    ringingUserIds: [],
    screenShareUserId: null,
    participants,
  } as unknown as CallView;
}

interface Harness {
  readonly engine: VoiceEngine;
  readonly port: VoicePort;
  readonly watchCallById: ReturnType<typeof vi.fn>;
  emit(call: CallView | null): void;
}

function harness(
  overrides: Partial<VoicePort> = {},
  flags: { current: FeatureFlags } = { current: DEFAULT_FEATURE_FLAGS },
  getIceServers?: () => readonly RTCIceServer[],
): Harness {
  let listener: ((call: CallView | null) => void) | null = null;
  const watchCallById = vi.fn((_id: string, next: (call: CallView | null) => void) => {
    listener = next;
    return () => {};
  });
  const port = {
    joinCall: vi.fn(async () => null),
    leaveCall: vi.fn(async () => null),
    endCall: vi.fn(async () => null),
    declineCall: vi.fn(async () => null),
    updateParticipant: vi.fn(async () => null),
    callHeartbeat: vi.fn(async () => null),
    sendSignal: vi.fn(async () => null),
    ackSignals: vi.fn(async () => null),
    startCall: vi.fn(async () => ({ callId: "call-1", created: true })),
    ...overrides,
  } as unknown as VoicePort;
  const subscriptions = {
    watchCall: () => () => {},
    watchCallById,
    watchSignals: () => () => {},
    watchIncoming: () => () => {},
    watchActiveCalls: () => () => {},
  } as unknown as VoiceSubscriptions;
  const engine = new VoiceEngine({
    port,
    subscriptions,
    userId: "me",
    clientId: "client-a",
    getSettings: () => DEFAULT_VOICE_SETTINGS,
    getFeatureFlags: () => flags.current,
    ...(getIceServers !== undefined ? { getIceServers } : {}),
  });
  return {
    engine,
    port,
    watchCallById,
    emit: (call) => {
      listener?.(call);
    },
  };
}

describe("relay credential before peers", () => {
  beforeEach(() => {
    mock.meshAudio.length = 0;
  });

  it("does not subscribe to the roster (which creates peers) until the credential arrives", async () => {
    const credentials = deferred<TurnCredentials | null>();
    const turnCredentials = vi.fn(() => credentials.promise);
    const { engine, watchCallById } = harness({ turnCredentials });

    const joined = engine.joinCall("call-1");
    await settle();
    expect(turnCredentials).toHaveBeenCalledTimes(1);
    expect(watchCallById).not.toHaveBeenCalled();

    credentials.resolve({
      urls: ["turn:relay.test:3478"],
      username: "u",
      credential: "c",
      ttlSeconds: 3600,
      expiresAt: Math.floor(Date.now() / 1000) + 3600,
    });
    await joined;
    expect(watchCallById).toHaveBeenCalledTimes(1);
    engine.dispose();
  });

  it("adds the relay alongside public STUN when the deployment configured no ICE servers", async () => {
    const { engine } = harness({ turnCredentials: async () => RELAY }, undefined, () => []);
    await engine.joinCall("call-1");
    expect(mock.meshHosts.at(-1)?.getIceServers()).toEqual([
      ...DEFAULT_STUN_SERVERS,
      { urls: ["turn:relay.test:3478"], username: "u", credential: "c" },
    ]);
    engine.dispose();
  });

  it("keeps an explicit deployment list without adding public STUN", async () => {
    const operator: RTCIceServer = { urls: ["stun:stun.operator.test:3478"] };
    const { engine } = harness({ turnCredentials: async () => RELAY }, undefined, () => [operator]);
    await engine.joinCall("call-1");
    expect(mock.meshHosts.at(-1)?.getIceServers()).toEqual([
      operator,
      { urls: ["turn:relay.test:3478"], username: "u", credential: "c" },
    ]);
    engine.dispose();
  });

  it("still joins when the backend has no relay", async () => {
    const { engine, watchCallById } = harness({ turnCredentials: async () => null });
    await engine.joinCall("call-1");
    expect(watchCallById).toHaveBeenCalledTimes(1);
    engine.dispose();
  });
});

describe("streaming-server hand-over", () => {
  beforeEach(() => {
    mock.meshAudio.length = 0;
    mock.remoteAudio.length = 0;
    mock.sfu.connect.mockReset();
    mock.sfu.setMic.mockReset();
    mock.sfu.setMic.mockImplementation(async () => {});
    mock.sfu.disconnect.mockClear();
  });

  it("does not open a room for a call that was left while its access request was pending", async () => {
    // The probe answers at once; the request made to connect is the one held.
    const held = deferred<SfuAccess | null>();
    let callScoped = 0;
    const sfuAccess = vi.fn(async (args: { callId: string; scope?: string }) => {
      if (args.scope !== "call") {
        return null;
      }
      callScoped += 1;
      return callScoped === 1 ? ACCESS : await held.promise;
    });
    const { engine, emit } = harness({ sfuAccess });
    await engine.joinCall("call-1");

    emit(bigCall());
    await settle();
    // Probe done, connect request in flight.
    expect(callScoped).toBe(2);

    await engine.leave();
    held.resolve(ACCESS);
    await settle();

    expect(mock.sfu.connect).not.toHaveBeenCalled();
    engine.dispose();
  });

  it("applies a mute made while the room was connecting", async () => {
    const connecting = deferred<boolean>();
    mock.sfu.connect.mockReturnValue(connecting.promise);
    const { engine, emit } = harness({ sfuAccess: async () => ACCESS });
    await engine.joinCall("call-1");

    emit(bigCall());
    await settle();
    expect(mock.sfu.connect).toHaveBeenCalledTimes(1);
    // The room was opened with the live microphone.
    expect(mock.sfu.connect.mock.calls[0]?.[1]).toMatchObject({ mic: mock.track });

    await engine.setMuted(true);
    connecting.resolve(true);
    await settle();

    expect(mock.sfu.setMic).toHaveBeenLastCalledWith(null);
    engine.dispose();
  });

  it("leaves the next call alone when the previous hand-over finishes after hang-up", async () => {
    const applying = deferred<void>();
    mock.sfu.connect.mockResolvedValue(true);
    mock.sfu.setMic.mockImplementationOnce(async () => await applying.promise);
    const { engine, emit } = harness({ sfuAccess: async () => ACCESS });
    await engine.joinCall("call-1");
    emit(bigCall());
    await settle();
    // The room is connected and the hand-over is waiting on the microphone.
    expect(mock.sfu.setMic).toHaveBeenCalledTimes(1);

    await engine.leave();
    await engine.joinCall("call-2");
    mock.remoteAudio.length = 0;
    mock.meshAudio.length = 0;

    applying.resolve();
    await settle();

    // Nothing from the finished hand-over touched the new call's mesh.
    expect(mock.remoteAudio).toEqual([]);
    expect(mock.meshAudio).not.toContain(null);
    engine.dispose();
  });

  it("leaves the next call alone when the previous fallback finishes after hang-up", async () => {
    mock.sfu.connect.mockResolvedValue(true);
    const flags = { current: DEFAULT_FEATURE_FLAGS };
    const { engine, emit } = harness({ sfuAccess: async () => ACCESS }, flags);
    await engine.joinCall("call-1");
    emit(bigCall());
    await settle();
    expect(mock.sfu.connect).toHaveBeenCalledTimes(1);

    // Falling back to the mesh closes the room, which takes a while.
    const closing = deferred<void>();
    mock.sfu.disconnect.mockImplementationOnce(async () => await closing.promise);
    flags.current = { ...DEFAULT_FEATURE_FLAGS, disableNewCallTransport: true };
    engine.refreshFeatureFlags();
    await settle();

    await engine.leave();
    await engine.joinCall("call-2");
    mock.remoteAudio.length = 0;
    mock.meshAudio.length = 0;

    closing.resolve();
    await settle();

    // Nothing from the finished fallback touched the new call's mesh.
    expect(mock.remoteAudio).toEqual([]);
    expect(mock.meshAudio).toEqual([]);
    engine.dispose();
  });

  it("keeps the microphone live when a mute made while connecting was undone", async () => {
    const connecting = deferred<boolean>();
    mock.sfu.connect.mockReturnValue(connecting.promise);
    const { engine, emit } = harness({ sfuAccess: async () => ACCESS });
    await engine.joinCall("call-1");
    emit(bigCall());
    await settle();

    await engine.setMuted(true);
    await settle();
    await engine.setMuted(false);
    connecting.resolve(true);
    await settle();

    expect(mock.sfu.setMic).toHaveBeenLastCalledWith(mock.track);
    engine.dispose();
  });
});

describe("kill switches", () => {
  beforeEach(() => {
    mock.meshAudio.length = 0;
    mock.sfu.connect.mockReset();
    mock.sfu.setMic.mockClear();
    mock.sfu.disconnect.mockClear();
  });

  it("keeps a large call on the mesh and advertises nothing when the transport is switched off", async () => {
    const sfuAccess = vi.fn(async (_args: { callId: string; scope?: string }) => ACCESS);
    const flags = { current: { ...DEFAULT_FEATURE_FLAGS, disableNewCallTransport: true } };
    const { engine, emit, port } = harness({ sfuAccess }, flags);
    await engine.joinCall("call-1");

    emit(bigCall());
    await settle();

    expect(sfuAccess.mock.calls.filter(([args]) => args.scope === "call")).toHaveLength(0);
    expect(mock.sfu.connect).not.toHaveBeenCalled();
    const updates = (port.updateParticipant as ReturnType<typeof vi.fn>).mock.calls;
    expect(updates.some(([args]) => "sfuCall" in (args as object))).toBe(false);
    engine.dispose();
  });

  it("returns a call in progress to the mesh when the switch is turned on", async () => {
    mock.sfu.connect.mockResolvedValue(true);
    const flags = { current: DEFAULT_FEATURE_FLAGS };
    const { engine, emit, port } = harness({ sfuAccess: async () => ACCESS }, flags);
    await engine.joinCall("call-1");
    emit(bigCall());
    await settle();
    expect(mock.sfu.connect).toHaveBeenCalledTimes(1);

    flags.current = { ...DEFAULT_FEATURE_FLAGS, disableNewCallTransport: true };
    engine.refreshFeatureFlags();
    await settle();

    expect(mock.sfu.disconnect).toHaveBeenCalled();
    // The mesh carries the microphone again, and the roster says this client left the server.
    expect(mock.meshAudio.at(-1)).toBe(mock.track);
    expect(port.updateParticipant).toHaveBeenLastCalledWith({ callId: "call-1", sfuCall: false });
    engine.dispose();
  });
});

describe("devices that finish opening after hang-up", () => {
  it("releases a microphone that opened for a call that already ended", async () => {
    const opening = deferred<void>();
    mock.devices.micGate = opening.promise;
    const { engine } = harness();

    const joining = engine.joinCall("call-1");
    await settle();
    await engine.leave();
    opening.resolve();
    await joining;
    await settle();

    expect(mock.devices.pipelineStops).toBe(1);
    expect(mock.devices.trackStops).toBeGreaterThan(0);
    engine.dispose();
  });

  it("does not let a replaced entry into the same call finish joining", async () => {
    const opening = deferred<void>();
    mock.devices.micGate = opening.promise;
    const { engine, port } = harness();

    // Join, leave and join the same call again while the microphone is opening:
    // the call id is the same, so only the entry itself can be told apart.
    const first = engine.joinCall("call-1");
    await settle();
    await engine.leave();
    const second = engine.joinCall("call-1");
    await settle();
    opening.resolve();
    await Promise.all([first, second]);
    await settle();

    const announcedCapability = (port.updateParticipant as ReturnType<typeof vi.fn>).mock.calls
      .map(([args]) => args as { sfuCall?: boolean })
      .filter((args) => args.sfuCall === true);
    expect(announcedCapability).toHaveLength(1);
    engine.dispose();
  });

  it("closes a camera that opened for a call that already ended", async () => {
    const { engine, port } = harness();
    await engine.joinCall("call-1");

    const opening = deferred<void>();
    mock.devices.cameraGate = opening.promise;
    const turningOn = engine.setCamera(true);
    await settle();
    await engine.leave();
    opening.resolve();
    await turningOn;
    await settle();

    expect(mock.devices.cameraOpen).toBe(false);
    expect(engine.getSnapshot().local.video).toBe(false);
    const updates = (port.updateParticipant as ReturnType<typeof vi.fn>).mock.calls;
    expect(updates.some(([args]) => (args as { video?: boolean }).video === true)).toBe(false);
    engine.dispose();
  });
});
