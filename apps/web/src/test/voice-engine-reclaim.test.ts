import {
  type CallView,
  DEFAULT_VOICE_SETTINGS,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { describe, expect, it, vi } from "vitest";
import { VoiceEngine } from "../lib/voice/call-engine";

/**
 * Every `calls.start`/`calls.join` claim opens a new seat generation on the
 * server, which makes the other participants drop their connection to this
 * seat and negotiate a new one. An engine that is already connected must
 * therefore never claim its own seat again when Start or Join is pressed for
 * the call it is in, or the peer it offers to would wait for an offer that
 * never comes.
 */
vi.mock("../lib/voice/mic-pipeline", () => ({
  openMicPipeline: async () => ({
    stream: { getAudioTracks: () => [], getTracks: () => [], getTracksSafe: () => [] },
    enhanced: false,
    setSettings: () => {},
    stop: () => {},
  }),
  micProcessingKey: () => "processing",
  subscribeVoiceIsolationAvailable: () => () => {},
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
    async collectStats(): Promise<unknown> {
      return new Map();
    }
  },
}));

function fakePort() {
  return {
    joinCall: vi.fn(async () => null),
    startCall: vi.fn(async () => ({ callId: "call-1", created: false })),
    leaveCall: vi.fn(async () => null),
    endCall: vi.fn(async () => null),
    declineCall: vi.fn(async () => null),
    updateParticipant: vi.fn(async () => null),
    callHeartbeat: vi.fn(async () => null),
    stayInCall: vi.fn(async () => null),
    sendSignal: vi.fn(async () => null),
    ackSignals: vi.fn(async () => null),
  } satisfies VoicePort;
}

function controlledSubscriptions() {
  const callWatchers: ((call: CallView | null) => void)[] = [];
  const subscriptions: VoiceSubscriptions = {
    watchCall: () => () => {},
    watchCallById: (_callId, onChange) => {
      callWatchers.push(onChange);
      return () => {};
    },
    watchSignals: () => () => {},
    watchIncoming: () => () => {},
    watchActiveCalls: () => () => {},
  };
  return {
    subscriptions,
    emitCall(call: CallView | null) {
      for (const watcher of callWatchers) {
        watcher(call);
      }
    },
  };
}

function liveCall(id: string, channelId: string): CallView {
  return {
    id,
    channelId,
    kind: "voice",
    status: "active",
    initiatorId: "me",
    ringingUserIds: [],
    screenShareUserId: null,
    startedAt: 0,
    participants: [
      {
        userId: "me",
        muted: false,
        deafened: false,
        video: false,
        sharingScreen: false,
        sfu: false,
        joinedAt: 0,
        clientId: "client-a",
        session: 1,
        speaking: false,
        audioLevel: 0,
        connection: "connected",
      },
    ],
  };
}

async function settle(): Promise<void> {
  for (let turn = 0; turn < 4; turn += 1) {
    await Promise.resolve();
  }
}

function engineWith(port: VoicePort, subscriptions: VoiceSubscriptions): VoiceEngine {
  return new VoiceEngine({
    port,
    subscriptions,
    userId: "me",
    clientId: "client-a",
    getSettings: () => DEFAULT_VOICE_SETTINGS,
  });
}

describe("claiming a seat this engine already holds", () => {
  it("does not join the call it is connected to again", async () => {
    const port = fakePort();
    const control = controlledSubscriptions();
    const engine = engineWith(port, control.subscriptions);
    await engine.joinCall("call-1");
    control.emitCall(liveCall("call-1", "channel-1"));
    await settle();

    expect(await engine.joinCall("call-1")).toEqual({ status: "joined", callId: "call-1" });

    expect(port.joinCall).toHaveBeenCalledTimes(1);
    expect(engine.getSnapshot().callId).toBe("call-1");
    engine.dispose();
  });

  it("does not start the call on a channel it is connected to again", async () => {
    const port = fakePort();
    const control = controlledSubscriptions();
    const engine = engineWith(port, control.subscriptions);
    await engine.joinCall("call-1");
    control.emitCall(liveCall("call-1", "channel-1"));
    await settle();

    expect(await engine.startCall({ channelId: "channel-1", kind: "voice" })).toEqual({
      status: "joined",
      callId: "call-1",
    });

    expect(port.startCall).not.toHaveBeenCalled();
    engine.dispose();
  });

  it("still claims a seat for another call, or after it left", async () => {
    const port = fakePort();
    const control = controlledSubscriptions();
    const engine = engineWith(port, control.subscriptions);
    await engine.joinCall("call-1");
    control.emitCall(liveCall("call-1", "channel-1"));
    await settle();

    await engine.startCall({ channelId: "channel-2", kind: "voice" });
    expect(port.startCall).toHaveBeenCalledTimes(1);

    await engine.leave();
    await engine.joinCall("call-1");
    expect(port.joinCall).toHaveBeenCalledTimes(2);
    engine.dispose();
  });
});
