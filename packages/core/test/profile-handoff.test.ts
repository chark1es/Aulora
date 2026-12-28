import { describe, expect, it, vi } from "vitest";
import { bridgePhase } from "../src/bridge-phase";
import { type ProfileHandoff, withProfileHandoff } from "../src/profile-handoff";
import { createMemoryProfileStore, type ServerProfile } from "../src/profiles";

function profile(host: string, name: string): ServerProfile {
  const url = `https://${host}`;
  return {
    id: url,
    baseUrl: url,
    name,
    iconSeed: "seed",
    version: "1.9.1",
    apiVersion: 1,
    convexUrl: `https://convex.${host}`,
    siteUrl: url,
    auth: { local: { enabled: true, signup: false }, providers: [] },
    addedAt: 1,
  };
}

function harness(store = createMemoryProfileStore()) {
  const written: ProfileHandoff[] = [];
  const onError = vi.fn();
  const handoff = withProfileHandoff(
    store,
    (value) => {
      written.push(value);
      return Promise.resolve();
    },
    onError,
  );
  return { ...handoff, written, onError };
}

describe("profile handoff", () => {
  it("writes addresses, names and the selection only", async () => {
    const { store, written } = harness();
    await store.add(profile("one.example.com", "One"));
    await store.add(profile("two.example.com", "Two"));
    await store.setActive("https://two.example.com");
    expect(written.at(-1)).toEqual({
      format: "aulora-profile-handoff",
      version: 1,
      activeAddress: "https://two.example.com",
      profiles: [
        { address: "https://one.example.com", name: "One" },
        { address: "https://two.example.com", name: "Two" },
      ],
    });
  });

  it("refreshes at startup and after a removal", async () => {
    const seeded = createMemoryProfileStore([profile("one.example.com", "One")]);
    const { store, refresh, written } = harness(seeded);
    await refresh();
    expect(written).toHaveLength(1);
    await store.setActive("https://one.example.com");
    await store.remove("https://one.example.com");
    expect(written.at(-1)).toMatchObject({ activeAddress: null, profiles: [] });
  });

  it("does not replace the file when the profiles cannot be read", async () => {
    const broken = {
      ...createMemoryProfileStore(),
      list: () => Promise.reject(new Error("locked")),
    };
    const { refresh, written, onError } = harness(broken);
    await refresh();
    expect(written).toEqual([]);
    expect(onError).toHaveBeenCalledOnce();
  });

  it("keeps the profile change when the write fails", async () => {
    const inner = createMemoryProfileStore();
    const onError = vi.fn();
    const { store } = withProfileHandoff(inner, () => Promise.reject(new Error("full")), onError);
    await store.add(profile("one.example.com", "One"));
    expect(await inner.list()).toHaveLength(1);
    expect(onError).toHaveBeenCalledOnce();
  });
});

describe("bridgePhase", () => {
  it("reads unknown and missing values as open", () => {
    expect(bridgePhase(undefined)).toBe("open");
    expect(bridgePhase({ bridge: null })).toBe("open");
    expect(bridgePhase({ bridge: { phase: "later" } })).toBe("open");
    expect(bridgePhase({ bridge: { phase: "frozen" } })).toBe("frozen");
  });
});
