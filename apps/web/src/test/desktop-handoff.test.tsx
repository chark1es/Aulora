import {
  createMemoryProfileStore,
  DEFAULT_VOICE_SETTINGS,
  type ServerProfile,
  SOUND_SETTINGS_KEY,
  VOICE_SETTINGS_KEY,
} from "@aulora/core";
import { act, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { THEME_STORAGE_KEY } from "../lib/theme";
import { ProfileProvider, useProfiles } from "../providers/ProfileProvider";

const PROFILE: ServerProfile = {
  id: "https://chat.example.com",
  baseUrl: "https://chat.example.com",
  name: "Acme",
  iconSeed: "acme",
  version: "1.9.1",
  apiVersion: 1,
  convexUrl: "https://convex.example.com",
  siteUrl: "https://chat.example.com",
  auth: { local: { enabled: true, signup: true }, providers: [] },
  addedAt: 0,
};

const loaded = vi.hoisted(() => ({ handoff: 0 }));

vi.mock("../lib/desktop-handoff", async (importOriginal) => {
  loaded.handoff += 1;
  return await importOriginal<typeof import("../lib/desktop-handoff")>();
});

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe("profile handoff", () => {
  it("is not loaded by a browser", async () => {
    render(<ProfileProvider store={createMemoryProfileStore([PROFILE])}>app</ProfileProvider>);
    await act(async () => undefined);
    expect(loaded.handoff).toBe(0);
  });

  it("is written on desktop at startup and after a change made outside the provider", async () => {
    const invoke = vi.fn(async (_command: string, _args?: unknown) => undefined);
    vi.stubGlobal("__TAURI__", { core: { invoke } });
    const written = () =>
      invoke.mock.calls
        .filter(([command]) => command === "write_profile_handoff")
        .map(([, args]) => (args as { handoff: { activeAddress: string | null } }).handoff);
    let store = createMemoryProfileStore([PROFILE]);
    // The connect screen writes to the provided store itself.
    function Capture() {
      store = useProfiles().store;
      return null;
    }
    render(
      <ProfileProvider store={store}>
        <Capture />
      </ProfileProvider>,
    );
    await waitFor(() => {
      expect(written()).toEqual([
        {
          format: "aulora-profile-handoff",
          version: 1,
          activeAddress: null,
          profiles: [{ address: "https://chat.example.com", name: "Acme" }],
        },
      ]);
    });
    await act(async () => {
      await store.setActive(PROFILE.id);
    });
    expect(written().at(-1)?.activeAddress).toBe("https://chat.example.com");
  });
});

describe("choices for this device", () => {
  function desktop() {
    const invoke = vi.fn(async (_command: string, _args?: unknown) => undefined);
    vi.stubGlobal("__TAURI__", { core: { invoke } });
    return () =>
      invoke.mock.calls
        .filter(([command]) => command === "write_choices_handoff")
        .map(([, args]) => (args as { handoff: unknown }).handoff);
  }

  it("are written on desktop at startup, without IDs of devices or anything else", async () => {
    const written = desktop();
    localStorage.setItem(THEME_STORAGE_KEY, "dark");
    localStorage.setItem("aulora.session.token", "synthetic-token");
    const voice = { ...DEFAULT_VOICE_SETTINGS, inputDeviceId: "synthetic-mic", pushToTalk: true };
    localStorage.setItem(VOICE_SETTINGS_KEY, JSON.stringify(voice));
    localStorage.setItem(SOUND_SETTINGS_KEY, JSON.stringify({ volume: 0.2 }));
    render(<ProfileProvider store={createMemoryProfileStore([PROFILE])}>app</ProfileProvider>);
    await waitFor(() => {
      expect(written()).toHaveLength(1);
    });
    expect(written()[0]).toMatchObject({
      theme: "dark",
      messageAlignment: null,
      voice: { pushToTalk: true },
      sounds: { volume: 0.2 },
    });
    expect(JSON.stringify(written())).not.toMatch(/synthetic|DeviceId/);
  });

  it("are written again when the window is hidden", async () => {
    const written = desktop();
    render(<ProfileProvider store={createMemoryProfileStore([PROFILE])}>app</ProfileProvider>);
    await waitFor(() => {
      expect(written()).toHaveLength(1);
    });
    localStorage.setItem(THEME_STORAGE_KEY, "light");
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    await waitFor(() => {
      expect(written().at(-1)).toMatchObject({ theme: "light" });
    });
    hidden.mockRestore();
  });
});
