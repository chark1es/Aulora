import {
  type CallView,
  DEFAULT_STUN_SERVERS,
  DEFAULT_VOICE_SETTINGS,
  type IceServerConfig,
  type TurnCredentials,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { describe, expect, it, vi } from "vitest";
import { MobileVoiceEngine } from "../src/lib/voice/call-engine";

/**
 * Calls between different networks need a relay when a direct path is blocked.
 * The engine fetches the member's short-lived TURN credential when it joins,
 * keeps public STUN beside it when the deployment configured no ICE servers,
 * and falls back to STUN alone when the backend has no relay or no mutation.
 */

const RELAY: TurnCredentials = {
  urls: ["turn:relay.test:3478", "turns:relay.test:5349"],
  username: "1800000000:me",
  credential: "signed",
  ttlSeconds: 3600,
  expiresAt: 4_000_000_000,
};

const RELAY_SERVER: IceServerConfig = {
  urls: ["turn:relay.test:3478", "turns:relay.test:5349"],
  username: "1800000000:me",
  credential: "signed",
};

/** Exposes the list the next peer connection would be created with. */
class ProbeEngine extends MobileVoiceEngine {
  iceForNewPeer(): readonly IceServerConfig[] {
    return this.ice.current();
  }
}

function fakePort(overrides: Partial<VoicePort> = {}): VoicePort {
  return {
    joinCall: vi.fn(async () => null),
    startCall: vi.fn(async () => ({ callId: "call-1", created: true })),
    leaveCall: vi.fn(async () => null),
    endCall: vi.fn(async () => null),
    declineCall: vi.fn(async () => null),
    updateParticipant: vi.fn(async () => null),
    callHeartbeat: vi.fn(async () => null),
    sendSignal: vi.fn(async () => null),
    ackSignals: vi.fn(async () => null),
    ...overrides,
  };
}

function subscriptions() {
  const watchCallById = vi.fn((_callId: string, _next: (call: CallView | null) => void) => {
    return () => {};
  });
  const value: VoiceSubscriptions = {
    watchCall: () => () => {},
    watchCallById,
    watchSignals: () => () => {},
    watchIncoming: () => () => {},
    watchActiveCalls: () => () => {},
  };
  return { value, watchCallById };
}

function engineWith(
  port: VoicePort,
  iceServers?: readonly { urls: string | readonly string[] }[],
): { engine: ProbeEngine; watchCallById: ReturnType<typeof subscriptions>["watchCallById"] } {
  const subs = subscriptions();
  const engine = new ProbeEngine({
    port,
    subscriptions: subs.value,
    userId: "me",
    clientId: "client-a",
    getSettings: () => DEFAULT_VOICE_SETTINGS,
    ...(iceServers !== undefined ? { iceServers } : {}),
  });
  return { engine, watchCallById: subs.watchCallById };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

describe("relay credential on mobile", () => {
  it("fetches the credential on join and adds it beside public STUN", async () => {
    const turnCredentials = vi.fn(async () => RELAY);
    const { engine } = engineWith(fakePort({ turnCredentials }), []);

    expect(await engine.joinCall("call-1")).toEqual({ status: "joined", callId: "call-1" });
    expect(turnCredentials).toHaveBeenCalledTimes(1);
    expect(engine.iceForNewPeer()).toEqual([...DEFAULT_STUN_SERVERS, RELAY_SERVER]);
    engine.dispose();
  });

  it("fetches the credential when starting a call too", async () => {
    const turnCredentials = vi.fn(async () => RELAY);
    const { engine } = engineWith(fakePort({ turnCredentials }));

    await engine.startCall({ channelId: "channel-1", kind: "voice" });
    expect(turnCredentials).toHaveBeenCalledTimes(1);
    expect(engine.iceForNewPeer()).toEqual([...DEFAULT_STUN_SERVERS, RELAY_SERVER]);
    engine.dispose();
  });

  it("waits for the credential before watching the roster, which creates peers", async () => {
    const credentials = deferred<TurnCredentials | null>();
    const { engine, watchCallById } = engineWith(
      fakePort({ turnCredentials: () => credentials.promise }),
    );

    const joined = engine.joinCall("call-1");
    for (let turn = 0; turn < 8; turn += 1) {
      await Promise.resolve();
    }
    expect(watchCallById).not.toHaveBeenCalled();

    credentials.resolve(RELAY);
    await joined;
    expect(watchCallById).toHaveBeenCalledTimes(1);
    expect(engine.iceForNewPeer()).toEqual([...DEFAULT_STUN_SERVERS, RELAY_SERVER]);
    engine.dispose();
  });

  it("keeps public STUN when the deployment has no relay", async () => {
    const { engine } = engineWith(fakePort({ turnCredentials: async () => null }));
    await engine.joinCall("call-1");
    expect(engine.iceForNewPeer()).toEqual(DEFAULT_STUN_SERVERS);
    engine.dispose();
  });

  it("keeps public STUN and still joins when an older backend rejects the mutation", async () => {
    const turnCredentials = vi.fn(async (): Promise<TurnCredentials | null> => {
      throw new Error("Could not find public function for 'turn:credentials'");
    });
    const { engine, watchCallById } = engineWith(fakePort({ turnCredentials }));

    expect(await engine.joinCall("call-1")).toEqual({ status: "joined", callId: "call-1" });
    expect(watchCallById).toHaveBeenCalledTimes(1);
    expect(engine.getSnapshot().error).toBeNull();
    expect(engine.iceForNewPeer()).toEqual(DEFAULT_STUN_SERVERS);
    engine.dispose();
  });

  it("does not add public STUN on top of an explicit deployment list", async () => {
    const operator = { urls: ["stun:stun.operator.test:3478"] };
    const { engine } = engineWith(fakePort({ turnCredentials: async () => RELAY }), [operator]);
    await engine.joinCall("call-1");
    expect(engine.iceForNewPeer()).toEqual([operator, RELAY_SERVER]);
    engine.dispose();
  });

  it("drops the credential when the call is left", async () => {
    const { engine } = engineWith(fakePort({ turnCredentials: async () => RELAY }));
    await engine.joinCall("call-1");
    await engine.leave();
    expect(engine.iceForNewPeer()).toEqual(DEFAULT_STUN_SERVERS);
    engine.dispose();
  });
});
