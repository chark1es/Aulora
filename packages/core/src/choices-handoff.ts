import {
  DEFAULT_SOUND_SETTINGS,
  mergeSoundSettings,
  SOUND_SETTINGS_KEY,
  type SoundEvent,
  type SoundSettings,
} from "./sounds";
import { DEFAULT_VOICE_SETTINGS, mergeVoiceSettings, VOICE_SETTINGS_KEY } from "./voice/settings";
import type { VoiceDeviceSettings } from "./voice/types";

/**
 * The choices that a person made for this device, which a 2.0 client reads once
 * from `migration/v1/choices.json`. See `docs/rust-redesign/client-handoff.md`.
 *
 * Only what is named here ever gets into the file. The chosen microphone,
 * speaker and camera stay behind: their IDs mean nothing outside this app’s web
 * view.
 */
export interface ChoicesHandoff {
  readonly format: "aulora-choices-handoff";
  readonly version: 1;
  /** Everything is `null` if nobody has changed it, so 2.0’s own default counts. */
  readonly theme: "system" | "dark" | "light" | null;
  readonly messageAlignment: "left" | "right" | null;
  readonly voice: VoiceChoices | null;
  readonly sounds: SoundSettings | null;
}

export type VoiceChoices = Omit<
  VoiceDeviceSettings,
  "inputDeviceId" | "outputDeviceId" | "cameraDeviceId"
>;

const THEME_KEY = "aulora.theme.v1";
const MESSAGE_ALIGNMENT_KEY = "aulora.messageAlignment.v1";
const THEMES = ["system", "dark", "light"] as const;
const ALIGNMENTS = ["left", "right"] as const;

/** The person’s own picture, which stays in this app’s storage. */
const OWN_PICTURE = "custom";

type Read = (_key: string) => string | null | Promise<string | null>;

/** Reads the four known entries. Throws if the storage can’t be read. */
export async function readChoicesHandoff(getItem: Read): Promise<ChoicesHandoff> {
  return {
    format: "aulora-choices-handoff",
    version: 1,
    theme: oneOf(await getItem(THEME_KEY), THEMES),
    messageAlignment: oneOf(await getItem(MESSAGE_ALIGNMENT_KEY), ALIGNMENTS),
    voice: voiceChoices(parsed(await getItem(VOICE_SETTINGS_KEY))),
    sounds: soundChoices(parsed(await getItem(SOUND_SETTINGS_KEY))),
  };
}

function oneOf<T extends string>(value: string | null, options: readonly T[]): T | null {
  return options.find((option) => option === value) ?? null;
}

function parsed(text: string | null): object | null {
  if (text === null) return null;
  try {
    const value: unknown = JSON.parse(text);
    return typeof value === "object" && !Array.isArray(value) ? value : null;
  } catch {
    return null;
  }
}

function voiceChoices(value: object | null): VoiceChoices | null {
  if (value === null) return null;
  const voice = mergeVoiceSettings(value);
  // Without the picture, the room would show. A blur keeps it hidden.
  const pictureStays = voice.backgroundImage === OWN_PICTURE;
  return {
    echoCancellation: voice.echoCancellation,
    noiseSuppression: voice.noiseSuppression,
    enhancedNoiseSuppression: voice.enhancedNoiseSuppression,
    voiceIsolation: voice.voiceIsolation,
    autoGainControl: voice.autoGainControl,
    inputVolume: voice.inputVolume,
    outputVolume: voice.outputVolume,
    pushToTalk: voice.pushToTalk,
    noiseGateThreshold: voice.noiseGateThreshold,
    mirrorCamera: voice.mirrorCamera,
    videoResolution: voice.videoResolution,
    backgroundEffect:
      pictureStays && voice.backgroundEffect === "image" ? "blur" : voice.backgroundEffect,
    backgroundBlur: voice.backgroundBlur,
    backgroundImage: pictureStays ? DEFAULT_VOICE_SETTINGS.backgroundImage : voice.backgroundImage,
    screenCodec: voice.screenCodec,
    streamResolution: voice.streamResolution,
    streamFrameRate: voice.streamFrameRate,
    streamAudio: voice.streamAudio,
    joinMuted: voice.joinMuted,
    joinWithCamera: voice.joinWithCamera,
  };
}

function soundChoices(value: object | null): SoundSettings | null {
  if (value === null) return null;
  const { enabled, volume, events } = mergeSoundSettings(value);
  // It takes the switches as they were stored, whatever that is.
  const switches: Readonly<Record<SoundEvent, unknown>> = events;
  const on = (event: SoundEvent) => {
    const stored = switches[event];
    return typeof stored === "boolean" ? stored : DEFAULT_SOUND_SETTINGS.events[event];
  };
  return {
    enabled,
    volume,
    events: {
      message: on("message"),
      mention: on("mention"),
      "call-ring": on("call-ring"),
      "call-connect": on("call-connect"),
      "call-join": on("call-join"),
      "call-leave": on("call-leave"),
    },
  };
}
