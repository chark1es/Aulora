import {
  type CallView,
  DEFAULT_VOICE_SETTINGS,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { describe, expect, it, vi } from "vitest";
import { MobileVoiceEngine } from "../src/lib/voice/call-engine";

/**
 * Every `calls.start`/`calls.join` claim opens a new seat generation on the
 * server, which makes the other participants drop their connection to this
 * seat and negotiate a new one. The chat header keeps its call buttons during
 * a direct call, so pressing one for the call this engine is already connected
 * to must not claim the seat again.
 */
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

async function connectedEngine(port: VoicePort) {
  const control = controlledSubscriptions();
  const engine = new MobileVoiceEngine({
    port,
    subscriptions: control.subscriptions,
    userId: "me",
    clientId: "client-a",
    getSettings: () => DEFAULT_VOICE_SETTINGS,
  });
  // No native WebRTC module in tests: the microphone fails, the call still joins.
  await engine.joinCall("call-1");
  control.emitCall(liveCall("call-1", "channel-1"));
  await settle();
  return engine;
}

describe("claiming a seat this engine already holds", () => {
  it("does not join or start the call it is connected to again", async () => {
    const port = fakePort();
    const engine = await connectedEngine(port);
    expect(engine.getSnapshot().callId).toBe("call-1");

    expect(await engine.joinCall("call-1")).toEqual({ status: "joined", callId: "call-1" });
    expect(await engine.startCall({ channelId: "channel-1", kind: "voice" })).toEqual({
      status: "joined",
      callId: "call-1",
    });

    expect(port.joinCall).toHaveBeenCalledTimes(1);
    expect(port.startCall).not.toHaveBeenCalled();
    engine.dispose();
  });

  it("still claims a seat for another call, or after it left", async () => {
    const port = fakePort();
    const engine = await connectedEngine(port);

    await engine.startCall({ channelId: "channel-2", kind: "voice" });
    expect(port.startCall).toHaveBeenCalledTimes(1);

    await engine.leave();
    await engine.joinCall("call-1");
    expect(port.joinCall).toHaveBeenCalledTimes(2);
    engine.dispose();
  });
});
