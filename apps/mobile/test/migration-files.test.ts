import { SOUND_SETTINGS_KEY, VOICE_SETTINGS_KEY } from "@aulora/core";
import { beforeEach, describe, expect, it, vi } from "vitest";

/** What a 2.0 build finds after it replaces this app. */

const phone = vi.hoisted(() => ({
  storage: new Map<string, string>(),
  locked: false,
  files: new Map<string, string>(),
  listener: undefined as ((state: string) => void) | undefined,
}));

vi.mock("@react-native-async-storage/async-storage", () => ({
  default: {
    getItem: async (key: string) => {
      if (phone.locked) throw new Error("locked");
      return phone.storage.get(key) ?? null;
    },
  },
}));
vi.mock("react-native", () => ({
  AppState: {
    addEventListener: (_event: string, listener: (state: string) => void) => {
      phone.listener = listener;
      return { remove: vi.fn() };
    },
  },
}));
vi.mock("expo-file-system", () => {
  class Directory {
    readonly path: string;
    readonly create = vi.fn();
    constructor(...parts: readonly string[]) {
      this.path = parts.join("/");
    }
  }
  class File {
    readonly path: string;
    constructor(directory: Directory, name: string) {
      this.path = `${directory.path}/${name}`;
    }
    async write(text: string) {
      phone.files.set(this.path, text);
    }
    async move(to: File) {
      phone.files.set(to.path, phone.files.get(this.path) ?? "");
      phone.files.delete(this.path);
    }
  }
  return { Directory, File, Paths: { document: "documents", cache: "cache" } };
});
vi.mock("../src/lib/recovery", () => ({ collectRecovery: async () => [] }));

import { watchHandoffFiles, writeChoicesHandoff } from "../src/lib/migration-files";

const CHOICES = "documents/migration/v1/choices.json";

function choices() {
  const text = phone.files.get(CHOICES);
  return text === undefined ? undefined : JSON.parse(text);
}

beforeEach(() => {
  phone.storage.clear();
  phone.files.clear();
  phone.locked = false;
});

describe("choices for this phone", () => {
  it("are written at startup and when the app leaves the foreground", async () => {
    phone.storage.set("aulora.auth.cookie", "synthetic-cookie");
    phone.storage.set(
      VOICE_SETTINGS_KEY,
      JSON.stringify({ joinMuted: true, inputDeviceId: "synthetic-mic" }),
    );
    watchHandoffFiles();
    await vi.waitFor(() => {
      expect(choices()).toMatchObject({ theme: null, voice: { joinMuted: true }, sounds: null });
    });
    expect([...phone.files.values()].join()).not.toMatch(/synthetic|DeviceId/);

    phone.storage.set(SOUND_SETTINGS_KEY, JSON.stringify({ enabled: false }));
    phone.listener?.("active");
    phone.listener?.("background");
    await vi.waitFor(() => {
      expect(choices()).toMatchObject({ sounds: { enabled: false } });
    });
    expect([...phone.files.keys()].filter((name) => name.endsWith(".new"))).toEqual([]);
  });

  it("stay as they were when the storage can’t be read", async () => {
    phone.files.set(CHOICES, '{"earlier":true}');
    phone.locked = true;
    await writeChoicesHandoff();
    expect(choices()).toEqual({ earlier: true });
  });
});
