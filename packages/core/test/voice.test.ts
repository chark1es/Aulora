import { describe, expect, it, vi } from "vitest";
import {
  CALL_ALONE_HINT_MESSAGE,
  CALL_ALONE_HINT_MS,
  type CallParticipantView,
  type CallView,
  callAloneRemainingMs,
  callElsewhereFromUnknown,
  callKindLabel,
  callOnAnotherDevice,
  callStatusLabel,
  claimCallSeat,
  createVoiceClientId,
  DEFAULT_VOICE_SETTINGS,
  ensureVoiceClientId,
  formatAloneCountdown,
  formatCallDuration,
  isOnAnotherDevice,
  isOnThisDevice,
  isParticipant,
  isRinging,
  isVoiceClientId,
  joinedElsewhere,
  loadVoiceSettings,
  memoryVoiceSettingsStore,
  mergeVoiceSettings,
  networkQuality,
  noiseSuppressionFlags,
  noiseSuppressionLevel,
  resolutionConstraints,
  saveVoiceSettings,
  shouldOffer,
  sortParticipants,
  streamProfile,
  type VoiceDeviceSettings,
} from "../src/index";

function participant(
  userId: string,
  overrides: Partial<CallParticipantView> = {},
): CallParticipantView {
  return {
    userId,
    muted: false,
    deafened: false,
    video: false,
    sharingScreen: false,
    sfu: false,
    joinedAt: 0,
    clientId: null,
    session: 1,
    speaking: false,
    audioLevel: 0,
    connection: "connected",
    ...overrides,
  };
}

function call(overrides: Partial<CallView> = {}): CallView {
  return {
    id: "call-1",
    channelId: "channel-1",
    kind: "voice",
    status: "active",
    initiatorId: "user-1",
    ringingUserIds: [],
    screenShareUserId: null,
    startedAt: 0,
    participants: [participant("user-1")],
    ...overrides,
  };
}

describe("voice settings", () => {
  it("exposes sane defaults", () => {
    expect(DEFAULT_VOICE_SETTINGS.echoCancellation).toBe(true);
    expect(DEFAULT_VOICE_SETTINGS.inputVolume).toBe(1);
    expect(DEFAULT_VOICE_SETTINGS.videoResolution).toBe("720p");
  });

  it("clamps volumes and rejects unknown enums", () => {
    const merged = mergeVoiceSettings({
      inputVolume: 99,
      outputVolume: -5,
      videoResolution: "4320p" as never,
      screenCodec: "vp8" as never,
    });
    expect(merged.inputVolume).toBe(2);
    expect(merged.outputVolume).toBe(0);
    expect(merged.videoResolution).toBe("720p");
    expect(merged.screenCodec).toBe("auto");
  });

  it("round-trips through a store and tolerates corrupt data", () => {
    const store = memoryVoiceSettingsStore();
    saveVoiceSettings(store, { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "mic-2" });
    expect(loadVoiceSettings(store).inputDeviceId).toBe("mic-2");

    store.setItem("aulora.voiceSettings.v1", "{not json");
    expect(loadVoiceSettings(store)).toEqual(DEFAULT_VOICE_SETTINGS);
  });

  it("keeps older stored settings valid and fills in the streaming options", () => {
    const merged = mergeVoiceSettings({ noiseSuppression: false, inputVolume: 1.5 });
    expect(merged.noiseSuppression).toBe(false);
    expect(merged.enhancedNoiseSuppression).toBe(false);
    expect(merged.backgroundEffect).toBe("none");
    expect(merged.streamResolution).toBe("1080p");
    expect(merged.streamFrameRate).toBe(60);
    expect(merged.streamAudio).toBe(true);
  });

  it("defaults voice isolation off and keeps stored settings without it valid", () => {
    expect(DEFAULT_VOICE_SETTINGS.voiceIsolation).toBe(false);
    expect(mergeVoiceSettings({ enhancedNoiseSuppression: true }).voiceIsolation).toBe(false);
    expect(mergeVoiceSettings({ voiceIsolation: true }).voiceIsolation).toBe(true);
    expect(mergeVoiceSettings({ voiceIsolation: "yes" as never }).voiceIsolation).toBe(false);
  });

  it("derives the noise suppression level, the most specific flag winning", () => {
    const flags = (noiseSuppression: boolean, enhanced: boolean, isolation: boolean) => ({
      noiseSuppression,
      enhancedNoiseSuppression: enhanced,
      voiceIsolation: isolation,
    });
    expect(noiseSuppressionLevel(flags(false, true, true))).toBe("off");
    expect(noiseSuppressionLevel(flags(true, false, false))).toBe("standard");
    expect(noiseSuppressionLevel(flags(true, true, false))).toBe("enhanced");
    expect(noiseSuppressionLevel(flags(true, true, true))).toBe("voiceIsolation");
    expect(noiseSuppressionLevel(flags(true, false, true))).toBe("voiceIsolation");
  });

  it("writes consistent flags for every level", () => {
    for (const level of ["off", "standard", "enhanced", "voiceIsolation"] as const) {
      expect(noiseSuppressionLevel(noiseSuppressionFlags(level))).toBe(level);
    }
    expect(noiseSuppressionFlags("voiceIsolation")).toEqual({
      noiseSuppression: true,
      enhancedNoiseSuppression: false,
      voiceIsolation: true,
    });
  });

  it("rejects an unknown effect, quality or malformed backdrop id", () => {
    const merged = mergeVoiceSettings({
      backgroundEffect: "sparkle" as never,
      backgroundBlur: "extreme" as never,
      backgroundImage: "../etc/passwd",
      streamResolution: "8k" as never,
      streamFrameRate: 24 as never,
    });
    expect(merged.backgroundEffect).toBe("none");
    expect(merged.backgroundBlur).toBe("strong");
    expect(merged.backgroundImage).toBe(DEFAULT_VOICE_SETTINGS.backgroundImage);
    expect(merged.streamResolution).toBe("1080p");
    expect(merged.streamFrameRate).toBe(60);
  });

  it("defaults screen sharing to 1080p at 60 fps", () => {
    expect(DEFAULT_VOICE_SETTINGS.streamResolution).toBe("1080p");
    expect(DEFAULT_VOICE_SETTINGS.streamFrameRate).toBe(60);
  });

  it("keeps valid stored resolution and frame rate", () => {
    const merged = mergeVoiceSettings({ streamResolution: "2160p", streamFrameRate: 30 });
    expect(merged.streamResolution).toBe("2160p");
    expect(merged.streamFrameRate).toBe(30);
  });

  it("migrates the legacy stream quality preset", () => {
    const legacy = (streamQuality: unknown) =>
      mergeVoiceSettings({ streamQuality } as Partial<VoiceDeviceSettings>);
    expect(legacy("balanced")).toMatchObject({ streamResolution: "1080p", streamFrameRate: 15 });
    expect(legacy("saver")).toMatchObject({ streamResolution: "720p", streamFrameRate: 15 });
    expect(legacy("smooth")).toMatchObject({ streamResolution: "1080p", streamFrameRate: 60 });
    expect(legacy("ultra")).toMatchObject({ streamResolution: "1080p", streamFrameRate: 60 });
    expect(legacy(undefined)).toMatchObject({ streamResolution: "1080p", streamFrameRate: 60 });
  });

  it("prefers new stream fields over the legacy preset", () => {
    const merged = mergeVoiceSettings({
      streamQuality: "saver",
      streamResolution: "1440p",
      streamFrameRate: 60,
    } as Partial<VoiceDeviceSettings>);
    expect(merged.streamResolution).toBe("1440p");
    expect(merged.streamFrameRate).toBe(60);
  });

  it("migrates a legacy preset only for the field that is missing", () => {
    const merged = mergeVoiceSettings({
      streamQuality: "saver",
      streamFrameRate: 30,
    } as Partial<VoiceDeviceSettings>);
    expect(merged.streamResolution).toBe("720p");
    expect(merged.streamFrameRate).toBe(30);
  });

  it("builds the stream budget from resolution and frame rate", () => {
    const table = {
      "720p": { size: [1280, 720], rates: [1_200_000, 2_000_000, 3_000_000] },
      "1080p": { size: [1920, 1080], rates: [2_200_000, 3_500_000, 5_000_000] },
      "1440p": { size: [2560, 1440], rates: [3_500_000, 5_500_000, 8_000_000] },
      "2160p": { size: [3840, 2160], rates: [6_000_000, 9_000_000, 13_000_000] },
    } as const;
    const fps = [15, 30, 60] as const;
    for (const [resolution, { size, rates }] of Object.entries(table)) {
      fps.forEach((frameRate, i) => {
        expect(streamProfile(resolution as keyof typeof table, frameRate)).toEqual({
          width: size[0],
          height: size[1],
          frameRate,
          maxBitrate: rates[i],
        });
      });
    }
  });

  it("maps resolutions to capture constraints", () => {
    expect(resolutionConstraints("360p").width).toBe(640);
    expect(resolutionConstraints("1080p").height).toBe(1080);
  });
});

describe("voice state helpers", () => {
  it("formats durations", () => {
    expect(formatCallDuration(0)).toBe("0:00");
    expect(formatCallDuration(65_000)).toBe("1:05");
    expect(formatCallDuration(3_661_000)).toBe("1:01:01");
  });

  it("labels calls", () => {
    expect(callKindLabel("video")).toBe("Video call");
    expect(callStatusLabel("ringing")).toBe("Ringing");
  });

  it("detects participants and ringing", () => {
    expect(isParticipant(call(), "user-1")).toBe(true);
    expect(isParticipant(call(), "user-2")).toBe(false);
    expect(isRinging(call({ status: "ringing", ringingUserIds: ["user-2"] }), "user-2")).toBe(true);
    expect(isRinging(call(), "user-2")).toBe(false);
  });

  it("orders screen, then video, then audio", () => {
    const sorted = sortParticipants([
      participant("a", { joinedAt: 3 }),
      participant("b", { video: true, joinedAt: 2 }),
      participant("c", { sharingScreen: true, joinedAt: 1 }),
    ]);
    expect(sorted.map((entry) => entry.userId)).toEqual(["c", "b", "a"]);
  });

  it("picks a deterministic offerer", () => {
    expect(shouldOffer("a", "b")).toBe(true);
    expect(shouldOffer("b", "a")).toBe(false);
  });

  it("buckets network quality", () => {
    expect(networkQuality(0, 30)).toBe("good");
    expect(networkQuality(0.05, 250)).toBe("fair");
    expect(networkQuality(0.2, 700)).toBe("poor");
  });

  it("tells this device from another one", () => {
    const here = call({
      participants: [participant("user-1", { clientId: "device-a" })],
    });
    const there = call({
      id: "call-2",
      participants: [participant("user-1", { clientId: "device-b" })],
    });
    expect(isOnThisDevice(here, "user-1", "device-a")).toBe(true);
    expect(isOnAnotherDevice(here, "user-1", "device-a")).toBe(false);
    expect(isOnAnotherDevice(there, "user-1", "device-a")).toBe(true);
    expect(isOnAnotherDevice(there, "user-1", null)).toBe(false);
    expect(callOnAnotherDevice([here, there], "user-1", "device-a")?.id).toBe("call-2");
  });

  it("treats an unclaimed seat as elsewhere unless this install is connected", () => {
    const unclaimed = call({
      participants: [participant("user-1", { clientId: null })],
    });
    expect(joinedElsewhere(unclaimed, "user-1", "device-b", null)).toBe(true);
    expect(joinedElsewhere(unclaimed, "user-1", "device-a", "call-1")).toBe(false);
    expect(joinedElsewhere(unclaimed, "user-2", "device-b", null)).toBe(false);
    const held = call({
      participants: [participant("user-1", { clientId: "device-a" })],
    });
    expect(joinedElsewhere(held, "user-1", "device-b", "call-1")).toBe(true);
    expect(joinedElsewhere(held, "user-1", "device-a", "call-1")).toBe(false);
  });
});

describe("call seat", () => {
  it("persists a client id", () => {
    const store = memoryVoiceSettingsStore();
    const first = ensureVoiceClientId(store);
    expect(isVoiceClientId(first)).toBe(true);
    expect(ensureVoiceClientId(store)).toBe(first);
  });

  it("asks before taking a seat held by another device, then retries on a stale roster", async () => {
    const elsewhere = call({
      participants: [participant("user-1", { clientId: "device-b" })],
    });
    const answers: boolean[] = [];
    const confirm = async () => {
      answers.push(true);
      return true;
    };
    let runs = 0;
    const result = await claimCallSeat({
      calls: [elsewhere],
      userId: "user-1",
      clientId: "device-a",
      confirm,
      run: async (takeover) => {
        runs += 1;
        if (runs === 1) {
          return { status: "elsewhere", callId: "call-1", channelId: "channel-1" };
        }
        expect(takeover).toBe(true);
        return { status: "joined", callId: "call-1" };
      },
    });
    expect(result).toEqual({ status: "joined", callId: "call-1" });
    expect(answers).toEqual([true, true]);
  });

  it("cancels when the user declines the switch", async () => {
    const elsewhere = call({
      participants: [participant("user-1", { clientId: "device-b" })],
    });
    let ran = false;
    const result = await claimCallSeat({
      calls: [elsewhere],
      userId: "user-1",
      clientId: "device-a",
      confirm: async () => false,
      run: async () => {
        ran = true;
        return { status: "joined", callId: "call-1" };
      },
    });
    expect(result.status).toBe("cancelled");
    expect(ran).toBe(false);
  });

  it("reads a call_elsewhere payload", () => {
    const error = callElsewhereFromUnknown({
      data: { code: "call_elsewhere", callId: "call-9", channelId: "channel-9" },
    });
    expect(error?.callId).toBe("call-9");
    expect(error?.channelId).toBe("channel-9");
    expect(callElsewhereFromUnknown(new Error("nope"))).toBeNull();
  });
});

describe("voice client id without Web Crypto", () => {
  it("still creates a valid id where globalThis.crypto is missing, as on Hermes", () => {
    vi.stubGlobal("crypto", undefined);
    try {
      const first = createVoiceClientId();
      const second = createVoiceClientId();
      expect(isVoiceClientId(first)).toBe(true);
      expect(first).not.toBe(second);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("solo-call countdown", () => {
  it("shows the warning only during the last minute before the deadline", () => {
    const deadline = 1_000_000;
    expect(callAloneRemainingMs(deadline, deadline - CALL_ALONE_HINT_MS - 1)).toBeNull();
    expect(callAloneRemainingMs(deadline, deadline - CALL_ALONE_HINT_MS)).toBe(CALL_ALONE_HINT_MS);
    expect(callAloneRemainingMs(deadline, deadline - 45_000)).toBe(45_000);
    expect(callAloneRemainingMs(deadline, deadline)).toBeNull();
    expect(callAloneRemainingMs(deadline, deadline + 1)).toBeNull();
  });

  it("stays hidden without a deadline or with a bad one", () => {
    expect(callAloneRemainingMs(null, 0)).toBeNull();
    expect(callAloneRemainingMs(undefined, 0)).toBeNull();
    expect(callAloneRemainingMs(Number.NaN, 0)).toBeNull();
  });

  it("formats a short countdown", () => {
    expect(formatAloneCountdown(60_000)).toBe("1:00");
    expect(formatAloneCountdown(45_000)).toBe("0:45");
    expect(formatAloneCountdown(1_500)).toBe("0:02");
    expect(formatAloneCountdown(0)).toBe("0:00");
  });

  it("announces a static hint instead of the ticking seconds", () => {
    expect(CALL_ALONE_HINT_MESSAGE).toContain("Press Stay to remain");
    // A digit would make assistive tech read a changing number every tick.
    expect(CALL_ALONE_HINT_MESSAGE).not.toMatch(/\d/);
  });
});
