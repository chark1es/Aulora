import { describe, expect, it } from "vitest";
import { readChoicesHandoff } from "../src/choices-handoff";
import { SOUND_SETTINGS_KEY } from "../src/sounds";
import { DEFAULT_VOICE_SETTINGS, VOICE_SETTINGS_KEY } from "../src/voice/settings";
import expected from "./fixtures/choices.json";

const THEME = "aulora.theme.v1";
const ALIGNMENT = "aulora.messageAlignment.v1";

function read(entries: Record<string, unknown>) {
  const values = new Map(
    Object.entries(entries).map(([key, value]) => [
      key,
      typeof value === "string" ? value : JSON.stringify(value),
    ]),
  );
  return readChoicesHandoff((key) => values.get(key) ?? null);
}

describe("readChoicesHandoff", () => {
  it("hands on what somebody has chosen", async () => {
    const choices = await read({
      [THEME]: expected.theme,
      [ALIGNMENT]: expected.messageAlignment,
      [VOICE_SETTINGS_KEY]: expected.voice,
      [SOUND_SETTINGS_KEY]: expected.sounds,
    });
    // The desktop shell and 2.0 read the same file in their tests.
    expect(choices).toEqual(expected);
  });

  it("says nothing about what nobody has changed", async () => {
    expect(await read({})).toEqual({
      format: "aulora-choices-handoff",
      version: 1,
      theme: null,
      messageAlignment: null,
      voice: null,
      sounds: null,
    });
  });

  it("holds only what is on its list", async () => {
    const asked: string[] = [];
    await readChoicesHandoff((key) => {
      asked.push(key);
      return null;
    });
    expect(asked).toEqual([THEME, ALIGNMENT, VOICE_SETTINGS_KEY, SOUND_SETTINGS_KEY]);

    const more = { token: "synthetic-token", inputDeviceId: "mic-1" };
    const choices = await read({
      [VOICE_SETTINGS_KEY]: { ...more, outputDeviceId: "speaker-1", cameraDeviceId: "camera-1" },
      [SOUND_SETTINGS_KEY]: { ...more, events: { ...more, message: false } },
    });
    expect(JSON.stringify(choices)).not.toMatch(/synthetic|DeviceId|mic-1|speaker-1|camera-1/);
    expect(choices.sounds?.events.message).toBe(false);
  });

  it("brings damaged values back into their limits", async () => {
    const choices = await read({
      [THEME]: "blue",
      [ALIGNMENT]: "top",
      [VOICE_SETTINGS_KEY]: { inputVolume: 9, videoResolution: "8k", backgroundImage: "../x" },
      [SOUND_SETTINGS_KEY]: { volume: -1, events: { message: "no", mention: false } },
    });
    expect(choices.theme).toBeNull();
    expect(choices.messageAlignment).toBeNull();
    expect(choices.voice).toMatchObject({
      inputVolume: 2,
      videoResolution: DEFAULT_VOICE_SETTINGS.videoResolution,
      backgroundImage: DEFAULT_VOICE_SETTINGS.backgroundImage,
    });
    expect(choices.sounds).toMatchObject({ volume: 0, events: { message: true, mention: false } });
    for (const damaged of ["{", "null", "[]", "7", ""]) {
      const { voice, sounds } = await read({
        [VOICE_SETTINGS_KEY]: damaged,
        [SOUND_SETTINGS_KEY]: damaged,
      });
      expect([voice, sounds]).toEqual([null, null]);
    }
  });

  it("hides the room behind a blur when the person’s own picture stays behind", async () => {
    const voice = { backgroundEffect: "image", backgroundImage: "custom" };
    expect((await read({ [VOICE_SETTINGS_KEY]: voice })).voice).toMatchObject({
      backgroundEffect: "blur",
      backgroundImage: "dusk",
    });
    const off = { backgroundEffect: "none", backgroundImage: "custom" };
    expect((await read({ [VOICE_SETTINGS_KEY]: off })).voice?.backgroundEffect).toBe("none");
  });

  it("fails when the storage can’t be read, so nothing replaces an earlier file", async () => {
    const locked = () => Promise.reject(new Error("locked"));
    await expect(readChoicesHandoff(locked)).rejects.toThrow("locked");
  });
});
