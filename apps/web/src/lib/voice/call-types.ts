/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import type {
  CallEndNotice,
  CallView,
  FeatureFlags,
  NoiseSuppressionLevel,
  VoiceDeviceSettings,
  VoicePort,
  VoiceSubscriptions,
} from "@aulora/core";
import type { VoiceLevelsStore } from "./levels";
import type { MicFallback } from "./mic-pipeline";

export interface VoiceLocalState {
  readonly muted: boolean;
  readonly deafened: boolean;
  readonly video: boolean;
  readonly sharingScreen: boolean;
}

export interface VoiceSnapshot {
  readonly callId: string | null;
  readonly call: CallView | null;
  readonly local: VoiceLocalState;
  readonly micStream: MediaStream | null;
  /**
   * Whether the microphone is live right now: in a call, with a microphone,
   * not muted or deafened and, in push-to-talk, the key held. Anything that
   * taps the microphone beyond the call itself (transcription) follows this.
   */
  readonly transmitting: boolean;
  /** The track to show in the local tile: screen while sharing, else camera. */
  readonly localVideoTrack: MediaStreamTrack | null;
  readonly remoteStreams: ReadonlyMap<string, MediaStream>;
  /** Screens relayed by the streaming server, keyed by the sharer's user id. */
  readonly remoteScreens: ReadonlyMap<string, MediaStream>;
  /** Remote users whose audio is currently above the speaking threshold. */
  readonly remoteSpeaking: ReadonlySet<string>;
  /**
   * Binds a remote tile's `<video>` element to the streaming server's
   * subscriber so adaptive-stream sizing can pick a simulcast layer. Returns
   * `false` when the peer mesh owns the media, in which case the tile keeps
   * using {@link remoteStreams}.
   */
  readonly attachRemoteVideo: (userId: string, element: HTMLVideoElement | null) => boolean;
  /**
   * Keeps a remote video track flowing while a picture-in-picture surface the
   * streaming server's subscriber cannot see (the desktop call window, a
   * floating video) shows it at `size`. Without it, adaptive streaming pauses a
   * camera whose in-app tile is hidden. Returns the release function; a no-op
   * for media the peer mesh carries, which never pauses.
   */
  readonly holdRemoteVideo: (
    track: MediaStreamTrack,
    size: { readonly width: number; readonly height: number },
  ) => () => void;
  /** Whether this device is currently transmitting speech. */
  readonly localSpeaking: boolean;
  readonly pending: boolean;
  readonly error: string | null;
  /** Set when the microphone/camera could not be acquired for this call. */
  readonly mediaError: string | null;
  /**
   * An automatic quality reduction the person can undo or dismiss, e.g. the
   * camera was turned off because the link stayed poor. `null` when none.
   */
  readonly qualityNotice: string | null;
  /**
   * Why the last call ended, when the person should be told. Stays set after
   * the call tears down until dismissed or a new call starts.
   */
  readonly endedNotice: CallEndNotice | null;
  /**
   * What the open microphone is actually running: `active` is the noise
   * suppression level, `fallback` says why it is below the one chosen, and
   * `stale` is set when it was opened for other settings than the current ones
   * (a reopen failed). `null` while there is no microphone.
   */
  readonly micProcessing: {
    readonly active: NoiseSuppressionLevel;
    readonly fallback: MicFallback | null;
    readonly stale: boolean;
  } | null;
}

export interface VoiceEngineOptions {
  readonly port: VoicePort;
  readonly subscriptions: VoiceSubscriptions;
  readonly userId: string;
  /** This install. A seat held by any other id is not ours. */
  readonly clientId: string;
  readonly getSettings: () => VoiceDeviceSettings;
  /** Read lazily on each peer so late-loaded deployment config still applies. */
  readonly getIceServers?: () => readonly RTCIceServer[];
  readonly onError?: (message: string) => void;
  /**
   * The server's kill switches, read on every decision so a change applies to
   * the call in progress. Absent in tests, which then run with every feature on.
   */
  readonly getFeatureFlags?: () => FeatureFlags;
  /**
   * Where high-frequency values (mic level, per-participant levels, link
   * quality) go. Absent in tests, which then get a private store.
   */
  readonly levels?: VoiceLevelsStore;
}
