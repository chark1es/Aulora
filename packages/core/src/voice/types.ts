/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
/**
 * Voice and video call domain types, shared by web, desktop and mobile.
 *
 * Like the rest of `@aulora/core` this module is framework-agnostic and
 * dependency-free. The backend (Convex) carries only call *state* and WebRTC
 * *signalling* payloads; the media itself is peer-to-peer and never touches the
 * server. Everything here is plain data so the call logic is unit-testable
 * without a browser or a device.
 */

/** A call is either audio-only or audio + video. */
export type CallKind = "voice" | "video";

/**
 * `ringing` means the call has been placed but nobody has answered yet (DM and
 * group-DM calls only). A voice channel call is `active` as soon as it exists.
 */
export type CallStatus = "ringing" | "active" | "ended";

export type CallSignalKind = "offer" | "answer" | "ice" | "renegotiate";

/** Peer connection health as reported by the local `RTCPeerConnection`. */
export type PeerConnectionState = "connecting" | "connected" | "reconnecting" | "failed";

/** How a participant's media is wired up. */
export type MediaDeviceKind = "audioinput" | "audiooutput" | "videoinput";

export interface MediaDeviceInfo {
  readonly deviceId: string;
  readonly kind: MediaDeviceKind;
  readonly label: string;
}

/** Largest size a screen or window share is captured and sent at. */
export type StreamResolution = "720p" | "1080p" | "1440p" | "2160p";

/** Frames per second a screen or window share asks for. */
export type StreamFrameRate = 15 | 30 | 60;

export type BackgroundEffect = "none" | "blur" | "image";

export type BackgroundBlur = "light" | "strong";

export interface VoiceDeviceSettings {
  /** Selected microphone; `null` means the system default. */
  readonly inputDeviceId: string | null;
  /** Selected speaker; `null` means the system default. */
  readonly outputDeviceId: string | null;
  /** Selected camera; `null` means the system default. */
  readonly cameraDeviceId: string | null;
  /** WebRTC audio constraints, wired straight into `getUserMedia`. */
  readonly echoCancellation: boolean;
  readonly noiseSuppression: boolean;
  /**
   * Runs a learned denoiser (RNNoise) on the microphone before it is sent.
   * Web and desktop only; when on, the browser's own suppression is disabled so
   * the signal is not processed twice.
   */
  readonly enhancedNoiseSuppression: boolean;
  /**
   * Runs the Hush speech-enhancement model on the microphone, which removes
   * background voices as well as noise. Web and desktop only, and only once the
   * user has downloaded the model to the device; otherwise the client falls
   * back to the next level down. Selected together with `noiseSuppression` and
   * `enhancedNoiseSuppression` (see `noiseSuppressionLevel`).
   */
  readonly voiceIsolation: boolean;
  readonly autoGainControl: boolean;
  /** Input gain applied client-side, 0..2 (1 is unity). */
  readonly inputVolume: number;
  /** Playback gain applied client-side, 0..2 (1 is unity). */
  readonly outputVolume: number;
  /** Mirrors the local self-view in video calls. */
  readonly mirrorCamera: boolean;
  readonly videoResolution: "360p" | "720p" | "1080p";
  /** Mutes the microphone unless a push-to-talk key is held. */
  readonly pushToTalk: boolean;
  /** Input level below which push-to-talk transmits nothing, 0..1. */
  readonly noiseGateThreshold: number;
  /** Preferred codec for screen share (text clarity); `auto` lets the browser choose. */
  readonly screenCodec: "auto" | "av1" | "vp9" | "h264";
  /** Largest size a shared screen or window is sent at; smaller surfaces are not upscaled. */
  readonly streamResolution: StreamResolution;
  /** Frame rate a shared screen or window asks for; higher is smoother but needs more upload. */
  readonly streamFrameRate: StreamFrameRate;
  /** Shares the audio of the captured screen, window or tab when the platform offers it. */
  readonly streamAudio: boolean;
  /** Camera background: untouched, blurred, or replaced by an image. Web and desktop only. */
  readonly backgroundEffect: BackgroundEffect;
  readonly backgroundBlur: BackgroundBlur;
  /** Id of a built-in backdrop, or `custom` for an image the user supplied. */
  readonly backgroundImage: string;
  /** Joins calls with the microphone already muted. */
  readonly joinMuted: boolean;
  /** Joins video calls with the camera already on. */
  readonly joinWithCamera: boolean;
}

/** A short-lived grant to join one call's room on the streaming server. */
export interface SfuAccess {
  readonly url: string;
  readonly token: string;
  /** Whether this user may publish a screen share. */
  readonly canPublish: boolean;
  /**
   * Track sources the grant allows. Absent on grants minted before the field
   * existed, where `canPublish` alone decides screen sharing.
   */
  readonly canPublishSources?: readonly string[];
  /** Epoch seconds at which the token stops being accepted on a new join. */
  readonly expiresAt?: number;
}

/**
 * One member's short-lived TURN credential (RFC 5766 time-limited HMAC). The
 * relay derives the password from a shared secret, so no long-lived password
 * exists on the client or in the roster.
 */
export interface TurnCredentials {
  readonly urls: readonly string[];
  readonly username: string;
  readonly credential: string;
  readonly ttlSeconds: number;
  /** Epoch seconds at which the relay stops accepting the credential. */
  readonly expiresAt: number;
}

/** One participant of a live call, as rendered by every client. */
export interface CallParticipantView {
  /** Participant key: a member id, or the guest session id for a guest. */
  readonly userId: string;
  /** The guest session id when this participant is a guest. */
  readonly guestId?: string | null;
  /** True for a guest; the client shows a Guest badge. */
  readonly isGuest?: boolean;
  /** The guest's display name; `null` for members (the member map owns it). */
  readonly displayName?: string | null;
  readonly muted: boolean;
  readonly deafened: boolean;
  readonly video: boolean;
  readonly sharingScreen: boolean;
  /**
   * The client can send and receive screen shares through the streaming server.
   * A sharer sends over the peer mesh to anyone without it, so older clients and
   * mobile keep working unchanged.
   */
  readonly sfu: boolean;
  /**
   * The client can carry microphone and camera through the streaming server
   * ("sfu-call" capability). Absent on older clients and mobile, which keeps a
   * mixed call entirely on the peer mesh.
   */
  readonly sfuCall?: boolean;
  readonly joinedAt: number;
  /**
   * Which client owns this seat. Set only on the viewer's own row; everyone
   * else sees `null`. A mismatch means this user is in the call from another
   * device.
   */
  readonly clientId: string | null;
  /**
   * Bumps when another device takes over the seat, so peers drop the old
   * connection and handshake with the new one.
   */
  readonly session: number;
  /** Local-only: remote audio level, 0..1. */
  readonly speaking: boolean;
  readonly audioLevel: number;
  readonly connection: PeerConnectionState;
}

export interface CallView {
  readonly id: string;
  /** The channel the call lives on, or `null` for a standalone scheduled room. */
  readonly channelId: string | null;
  readonly kind: CallKind;
  readonly status: CallStatus;
  readonly initiatorId: string;
  /** Users still being rung (DM/group-DM calls); empty for voice channels. */
  readonly ringingUserIds: readonly string[];
  readonly screenShareUserId: string | null;
  readonly startedAt: number;
  readonly participants: readonly CallParticipantView[];
  /**
   * True while a transcription session is active. Every participant, including
   * a guest, sees the indicator and the opt-out notice.
   */
  readonly transcribing?: boolean;
  readonly transcriptionSessionId?: string | null;
  /** Set when this call was created for a scheduled call. */
  readonly scheduledCallId?: string | null;
  /** True when the call has no channel (a standalone scheduled room). */
  readonly standalone?: boolean;
  readonly guestCount?: number;
  /**
   * Server clock time at which a still-solo call is disconnected, or `null`
   * when more than one person is in it. Absent on older backends that do not
   * run the solo-call timeout; clients then hide the warning.
   */
  readonly aloneDeadline?: number | null;
  /**
   * The configured solo-call window in seconds, when known. Present on a call
   * that ended for being solo too, so the notice can name the real duration.
   */
  readonly aloneTimeoutSeconds?: number | null;
  /**
   * Why the call ended, when it was not simply the last participant leaving.
   * `alone` is the solo-call timeout; older backends omit the field.
   */
  readonly endedReason?: string | null;
}

/**
 * A notice shown after a call ends for a reason the person should know about.
 * `alone-timeout` means the server disconnected them for being the only person
 * in the call; `timeoutSeconds` is the workspace's configured window when the
 * backend reported it.
 */
export type CallEndNotice = {
  readonly kind: "alone-timeout";
  readonly timeoutSeconds: number | null;
};

export interface CallSignalRow {
  readonly id: string;
  readonly callId: string;
  readonly fromUserId: string;
  readonly toUserId: string;
  readonly kind: CallSignalKind;
  readonly payload: string;
  readonly createdAt: number;
  /** Seat generation of the sender. Peers ignore envelopes from an older one. */
  readonly session: number;
}

/**
 * Imperative voice backend: call lifecycle, participant state and signalling.
 * The media path never crosses this boundary.
 */
export interface VoicePort {
  /** Starts a call on a channel, or returns the active one. Rungs `ringingUserIds`. */
  startCall(args: {
    readonly channelId: string;
    readonly kind: CallKind;
    readonly ringingUserIds?: readonly string[];
    /**
     * Set after the user confirms they will be disconnected on the other
     * device. Without it, a seat held by a different client is rejected.
     */
    readonly takeover?: boolean;
  }): Promise<{ callId: string; created: boolean }>;
  joinCall(args: { readonly callId: string; readonly takeover?: boolean }): Promise<null>;
  leaveCall(args: { readonly callId: string }): Promise<null>;
  endCall(args: { readonly callId: string }): Promise<null>;
  /** Declines a ringing DM call without joining. */
  declineCall(args: { readonly callId: string }): Promise<null>;
  updateParticipant(args: {
    readonly callId: string;
    readonly muted?: boolean;
    readonly deafened?: boolean;
    readonly video?: boolean;
    readonly sharingScreen?: boolean;
    readonly sfu?: boolean;
    /** Whether this client can carry call media through the streaming server. */
    readonly sfuCall?: boolean;
  }): Promise<null>;
  /**
   * Credentials for the optional streaming server, or `null` when the workspace
   * has none. Absent on clients that only support the peer mesh.
   */
  sfuAccess?(args: {
    readonly callId: string;
    /**
     * `screen` (default) grants screen-share publishing; `call` grants
     * microphone and camera for the SFU call transport.
     */
    readonly scope?: "screen" | "call";
  }): Promise<SfuAccess | null>;
  /**
   * A short-lived TURN credential for this member, or `null` when the
   * deployment has no TURN server. Absent on clients that only use the built-in
   * STUN defaults.
   */
  turnCredentials?(): Promise<TurnCredentials | null>;
  /** Keeps the participant row fresh so the server can sweep abandoned calls. */
  callHeartbeat(args: { readonly callId: string }): Promise<null>;
  /**
   * Restarts the solo-call countdown for this device. Optional because clients
   * from before the feature never call it; a client talking to an older
   * backend that lacks the mutation ignores the failure.
   */
  stayInCall?(args: { readonly callId: string }): Promise<null>;
  sendSignal(args: {
    readonly callId: string;
    readonly toUserId: string;
    readonly kind: CallSignalKind;
    readonly payload: string;
    /**
     * More payloads carried by the same envelope, for pooled ICE candidates.
     * `payload` repeats the first one so a backend that predates batching can
     * still accept the signal.
     */
    readonly payloads?: readonly string[];
  }): Promise<null>;
  /** Removes signalling rows this client has already processed. */
  ackSignals(args: { readonly signalIds: readonly string[] }): Promise<null>;
}

/** Live voice state, mirroring `VoicePort`. */
export interface VoiceSubscriptions {
  /** The active call on a channel, if any. */
  watchCall(channelId: string, onChange: (call: CallView | null) => void): () => void;
  /** The live state of one call. */
  watchCallById(callId: string, onChange: (call: CallView | null) => void): () => void;
  /** Signalling rows addressed to the caller for one call. */
  watchSignals(callId: string, onChange: (signals: readonly CallSignalRow[]) => void): () => void;
  /** Calls currently ringing the caller (DM/group-DM). */
  watchIncoming(onChange: (calls: readonly CallView[]) => void): () => void;
  /** Every live call in the workspace, for channel indicators. */
  watchActiveCalls(onChange: (calls: readonly CallView[]) => void): () => void;
}
