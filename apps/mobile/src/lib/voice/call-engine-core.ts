import {
  type CallEndNotice,
  type CallKind,
  type CallSeatResult,
  type CallSignalRow,
  type CallView,
  IceServerSource,
  isCallElsewhereError,
  type PeerConnectionState,
  type VoiceDeviceSettings,
  type VoicePort,
  type VoiceSubscriptions,
} from "@aulora/core";
import { messageOf } from "./call-engine-helpers";
import {
  endTrack,
  type VoiceIceCandidateInit,
  type VoicePeerConnection,
  type VoiceStream,
  type VoiceTrack,
  type VoiceTransceiver,
} from "./webrtc";

/**
 * The mobile WebRTC mesh call engine.
 *
 * One `RTCPeerConnection` per remote participant, media flowing peer-to-peer;
 * Convex carries only the SDP/ICE envelopes and the roster. The architecture
 * mirrors the web engine exactly:
 *  - a persistent audio *and* video transceiver per peer, so camera and screen
 *    toggles swap tracks with no renegotiation round-trip;
 *  - Opus tuned for voice, video tuned for motion vs. screen clarity;
 *  - a deterministic offerer (`shouldOffer`) so both peers agree silently.
 *
 * Plain TypeScript (no React) reporting every change through a single
 * `onChange` listener; the provider mirrors that into React state.
 */

export interface MobileVoiceLocalState {
  readonly muted: boolean;
  readonly deafened: boolean;
  readonly video: boolean;
  readonly sharingScreen: boolean;
}

export interface MobileVoiceSnapshot {
  readonly callId: string | null;
  readonly call: CallView | null;
  readonly local: MobileVoiceLocalState;
  readonly micStream: VoiceStream | null;
  /** The track to show in the local tile: screen while sharing, else camera. */
  readonly localVideoTrack: VoiceTrack | null;
  readonly remoteStreams: ReadonlyMap<string, VoiceStream>;
  /** Per-remote-participant audio level, 0..1, derived from RTP stats. */
  readonly remoteLevels: ReadonlyMap<string, number>;
  readonly micLevel: number;
  /** Whether this build exposes live mic levels (needed by push-to-talk). */
  readonly micLevelAvailable: boolean;
  readonly pending: boolean;
  readonly error: string | null;
  /** A notice to show after the server disconnected this device from a call. */
  readonly endedNotice: CallEndNotice | null;
}

export interface MobileVoiceEngineOptions {
  readonly port: VoicePort;
  readonly subscriptions: VoiceSubscriptions;
  readonly userId: string;
  /** This install. A seat held by any other id is not ours. */
  readonly clientId: string;
  readonly getSettings: () => VoiceDeviceSettings;
  /**
   * The deployment's `AULORA_ICE_SERVERS`. Empty or absent means public STUN;
   * the member's relay credential is added on top either way.
   */
  readonly iceServers?: readonly { urls: string | readonly string[] }[];
  readonly onError?: (message: string) => void;
}

export interface Peer {
  readonly pc: VoicePeerConnection;
  readonly stream: VoiceStream;
  readonly initiator: boolean;
  readonly pendingCandidates: VoiceIceCandidateInit[];
  connection: PeerConnectionState;
  /** The offerer's own transceivers; the answerer inherits the remote's. */
  audioTx?: VoiceTransceiver;
  videoTx?: VoiceTransceiver;
  /** Seat generation this connection was opened against. */
  session: number;
}

/** Whether two per-participant level maps hold the same values. */
function sameLevels(a: ReadonlyMap<string, number>, b: ReadonlyMap<string, number>): boolean {
  if (a.size !== b.size) {
    return false;
  }
  for (const [key, value] of a) {
    if (b.get(key) !== value) {
      return false;
    }
  }
  return true;
}

/** Whether two per-participant stream maps point at the same streams. */
function sameStreams(
  a: ReadonlyMap<string, VoiceStream>,
  b: ReadonlyMap<string, VoiceStream>,
): boolean {
  if (a.size !== b.size) {
    return false;
  }
  for (const [key, value] of a) {
    if (b.get(key) !== value) {
      return false;
    }
  }
  return true;
}

const HEARTBEAT_MS = 15_000;

/** How long joining waits for the relay credential before peers start without it. */
const ICE_PRELOAD_MS = 2_000;

/**
 * Shared engine state, lifecycle and call observation. Media handling is added
 * in {@link CallEngineMedia}; the peer mesh in {@link MobileVoiceEngine}.
 */
export abstract class CallEngineCore {
  protected readonly port: VoicePort;
  protected readonly subscriptions: VoiceSubscriptions;
  protected readonly userId: string;
  protected readonly clientId: string;
  protected readonly getSettings: () => VoiceDeviceSettings;
  /** The ICE servers new peers use: deployment list or public STUN, plus the relay. */
  protected readonly ice: IceServerSource;
  protected readonly onError: (message: string) => void;
  protected readonly listeners = new Set<() => void>();

  protected callId: string | null = null;
  protected call: CallView | null = null;
  protected local: MobileVoiceLocalState = {
    muted: false,
    deafened: false,
    video: false,
    sharingScreen: false,
  };
  protected micStream: VoiceStream | null = null;
  protected cameraTrack: VoiceTrack | null = null;
  protected screenTrack: VoiceTrack | null = null;
  protected micLevel = 0;
  protected micLevelAvailable = false;
  protected levelUnsub: (() => void) | null = null;
  protected pending = false;
  protected error: string | null = null;
  /** Why the server ended the last call, kept after teardown for the notice. */
  protected endedNotice: CallEndNotice | null = null;

  protected readonly peers = new Map<string, Peer>();
  protected readonly remoteStreams = new Map<string, VoiceStream>();
  protected readonly remoteLevels = new Map<string, number>();
  protected readonly processedSignals = new Set<string>();
  /** Last snapshot handed out, reused while nothing it represents changed. */
  protected cachedSnapshot: MobileVoiceSnapshot | null = null;
  protected callUnsub: (() => void) | null = null;
  protected signalUnsub: (() => void) | null = null;
  protected heartbeat: ReturnType<typeof setInterval> | null = null;
  protected levelHunt: ReturnType<typeof setInterval> | null = null;
  /** Bumped on every teardown, so a join that was replaced while waiting stops. */
  protected callEpoch = 0;

  constructor(options: MobileVoiceEngineOptions) {
    this.port = options.port;
    this.subscriptions = options.subscriptions;
    this.userId = options.userId;
    this.clientId = options.clientId;
    this.getSettings = options.getSettings;
    const configured = options.iceServers ?? [];
    this.ice = new IceServerSource({
      base: () => configured,
      // An older backend without the mutation rejects it; the source keeps STUN.
      fetchTurn: async () => (await this.port.turnCredentials?.()) ?? null,
    });
    this.onError = options.onError ?? (() => {});
  }

  // ---- Observation ---------------------------------------------------------

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  protected emit(): void {
    for (const listener of this.listeners) {
      listener();
    }
  }

  getSnapshot(): MobileVoiceSnapshot {
    // Snapshot the maps so an in-place mutation is still detected as a change;
    // the stream objects themselves are shared, so track changes stay visible.
    const remoteStreams = new Map(this.remoteStreams);
    const remoteLevels = new Map(this.remoteLevels);
    const localVideoTrack = this.screenTrack ?? this.cameraTrack;
    const previous = this.cachedSnapshot;
    if (
      previous !== null &&
      previous.callId === this.callId &&
      previous.call === this.call &&
      previous.local === this.local &&
      previous.micStream === this.micStream &&
      previous.localVideoTrack === localVideoTrack &&
      previous.pending === this.pending &&
      previous.error === this.error &&
      previous.endedNotice === this.endedNotice &&
      previous.micLevelAvailable === this.micLevelAvailable &&
      previous.micLevel === this.micLevel &&
      sameLevels(previous.remoteLevels, remoteLevels) &&
      sameStreams(previous.remoteStreams, remoteStreams)
    ) {
      return previous;
    }
    const snapshot: MobileVoiceSnapshot = {
      callId: this.callId,
      call: this.call,
      local: this.local,
      micStream: this.micStream,
      localVideoTrack,
      remoteStreams,
      remoteLevels,
      micLevel: this.micLevel,
      micLevelAvailable: this.micLevelAvailable,
      pending: this.pending,
      error: this.error,
      endedNotice: this.endedNotice,
    };
    this.cachedSnapshot = snapshot;
    return snapshot;
  }

  isActive(): boolean {
    return this.callId !== null;
  }

  // ---- Call lifecycle ------------------------------------------------------

  /**
   * The call this engine is already connected to on `channelId`, if any. Start
   * and Join stay no-ops for it (the chat header's call buttons stay visible
   * during a direct call): every seat claim opens a new seat generation on the
   * server, and the peers would drop this working connection for one this
   * engine never opens.
   */
  protected liveCallOn(channelId: string): string | null {
    const call = this.call;
    if (this.callId === null || call === null || call.status === "ended") {
      return null;
    }
    return call.channelId === channelId ? this.callId : null;
  }

  async startCall(args: {
    readonly channelId: string;
    readonly kind: CallKind;
    readonly ringingUserIds?: readonly string[];
    readonly takeover?: boolean;
  }): Promise<Exclude<CallSeatResult, { status: "cancelled" }>> {
    const live = this.liveCallOn(args.channelId);
    if (live !== null) {
      return { status: "joined", callId: live };
    }
    this.setError(null);
    this.pending = true;
    this.emit();
    try {
      const result = await this.port.startCall(args);
      await this.enter(result.callId);
      return { status: "joined", callId: result.callId };
    } catch (error) {
      if (isCallElsewhereError(error)) {
        return { status: "elsewhere", callId: error.callId, channelId: error.channelId };
      }
      this.setError(messageOf(error));
      return { status: "failed" };
    } finally {
      this.pending = false;
      this.emit();
    }
  }

  async joinCall(
    callId: string,
    options?: { readonly takeover?: boolean },
  ): Promise<Exclude<CallSeatResult, { status: "cancelled" }>> {
    if (this.callId === callId) {
      return { status: "joined", callId };
    }
    this.setError(null);
    this.pending = true;
    this.emit();
    try {
      await this.port.joinCall({
        callId,
        ...(options?.takeover === true ? { takeover: true } : {}),
      });
      await this.enter(callId);
      return { status: "joined", callId };
    } catch (error) {
      if (isCallElsewhereError(error)) {
        return { status: "elsewhere", callId: error.callId, channelId: error.channelId };
      }
      this.setError(messageOf(error));
      return { status: "failed" };
    } finally {
      this.pending = false;
      this.emit();
    }
  }

  async declineCall(callId: string): Promise<void> {
    try {
      await this.port.declineCall({ callId });
    } catch (error) {
      this.setError(messageOf(error));
    }
  }

  async leave(): Promise<void> {
    const callId = this.callId;
    this.enterTeardown();
    if (callId !== null) {
      try {
        await this.port.leaveCall({ callId });
      } catch {
        // Leaving is best-effort; the server sweep cleans a dropped client.
      }
    }
  }

  async endCall(): Promise<void> {
    const callId = this.callId;
    this.enterTeardown();
    if (callId !== null) {
      try {
        await this.port.endCall({ callId });
      } catch (error) {
        this.setError(messageOf(error));
      }
    }
  }

  protected async enter(callId: string): Promise<void> {
    if (this.callId === callId) {
      return;
    }
    this.enterTeardown();
    // A fresh call replaces whatever notice the last one left.
    this.endedNotice = null;
    const epoch = this.callEpoch;
    this.callId = callId;
    this.processedSignals.clear();
    // Peers are created as soon as the roster arrives and keep the ICE servers
    // they start with, so the relay credential is fetched first.
    await this.preloadIce();
    if (epoch !== this.callEpoch) {
      return;
    }
    const watched = callId;
    this.callUnsub = this.subscriptions.watchCallById(callId, (call) => {
      if (this.callId !== watched) {
        return;
      }
      void this.onCallUpdate(call);
    });
    this.signalUnsub = this.subscriptions.watchSignals(callId, (signals) => {
      void this.onSignals(signals);
    });
    this.heartbeat = setInterval(() => {
      if (this.callId !== null) {
        void this.port.callHeartbeat({ callId: this.callId }).catch(() => undefined);
      }
    }, HEARTBEAT_MS);
    this.startRemoteLevelHunt();
    await this.acquireMic();
    const settings = this.getSettings();
    this.local = { ...this.local, muted: settings.joinMuted };
    if (this.micStream !== null) {
      for (const track of this.micStream.getAudioTracks()) {
        track.enabled = !settings.joinMuted;
      }
    }
    void this.port.updateParticipant({ callId, muted: settings.joinMuted }).catch(() => undefined);
    this.emit();
  }

  /** Waits briefly for the relay credential; never fails the join. */
  private async preloadIce(): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, ICE_PRELOAD_MS);
    });
    try {
      await Promise.race([this.ice.load(), timeout]);
    } finally {
      clearTimeout(timer);
    }
  }

  protected enterTeardown(): void {
    this.callEpoch += 1;
    this.ice.dispose();
    this.callUnsub?.();
    this.signalUnsub?.();
    this.callUnsub = null;
    this.signalUnsub = null;
    if (this.heartbeat !== null) {
      clearInterval(this.heartbeat);
      this.heartbeat = null;
    }
    if (this.levelHunt !== null) {
      clearInterval(this.levelHunt);
      this.levelHunt = null;
    }
    this.remoteLevels.clear();
    this.closeAllPeers();
    this.stopLevelMeter();
    this.micStream?.getTracks().forEach((track) => {
      track.stop();
    });
    this.micStream = null;
    this.cameraTrack?.stop();
    this.cameraTrack = null;
    endTrack(this.screenTrack);
    this.screenTrack = null;
    this.remoteStreams.clear();
    this.callId = null;
    this.call = null;
    this.local = { muted: false, deafened: false, video: false, sharingScreen: false };
    this.processedSignals.clear();
    this.emit();
  }

  // ---- Errors --------------------------------------------------------------

  setError(message: string | null): void {
    this.error = message;
    if (message !== null) {
      this.onError(message);
    }
    this.emit();
  }

  clearError(): void {
    this.error = null;
    this.emit();
  }

  /** Hides the notice shown after a server-side solo-call disconnect. */
  dismissEndedNotice(): void {
    if (this.endedNotice === null) {
      return;
    }
    this.endedNotice = null;
    this.emit();
  }

  /**
   * Restarts the solo-call countdown for this device. A backend from before the
   * mutation existed rejects it; that is harmless because the server-side
   * scheduled enforcement is still the authority. Clients that never call this
   * are unaffected.
   */
  async stayInCall(): Promise<void> {
    const callId = this.callId;
    const stay = this.port.stayInCall;
    if (callId === null || stay === undefined) {
      return;
    }
    try {
      await stay.call(this.port, { callId });
    } catch {
      // Older backend: the timer cannot be reset from this client.
    }
  }

  dispose(): void {
    this.enterTeardown();
    this.listeners.clear();
  }

  // ---- Hooks implemented by the media/peer layers --------------------------

  protected abstract onCallUpdate(call: CallView | null): Promise<void>;
  protected abstract onSignals(signals: readonly CallSignalRow[]): Promise<void>;
  protected abstract closeAllPeers(): void;
  protected abstract acquireMic(): Promise<void>;
  protected abstract startRemoteLevelHunt(): void;
  protected abstract stopLevelMeter(): void;
}
