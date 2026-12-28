import { describe, expect, it, vi } from "vitest";

vi.mock("@react-native-async-storage/async-storage", () => ({ default: {} }));

import { draftStorageKey, storedDraft } from "../src/lib/drafts";
import { mobileOutboxStore } from "../src/lib/outbox-store";
import { collectRecovery } from "../src/lib/recovery";

const SERVER = "https://chat.example.com";

function disk() {
  const values = new Map<string, string>();
  return {
    values,
    getAllKeys: async () => [...values.keys()],
    getItem: async (key: string) => values.get(key) ?? null,
    setItem: async (key: string, value: string) => {
      values.set(key, value);
    },
    removeItem: async (key: string) => {
      values.delete(key);
    },
  };
}

function queued(id: string, text: string) {
  return {
    id,
    channelId: "general",
    text,
    mentionUserIds: [],
    createdAt: 1,
    attempts: 0,
    nextAttemptAt: 0,
    status: "pending" as const,
  };
}

async function seeded() {
  const storage = disk();
  await mobileOutboxStore(storage, SERVER, "alice").put(queued("a1", "from alice"));
  await mobileOutboxStore(storage, SERVER, "bob").put(queued("b1", "from bob"));
  const draftKey = draftStorageKey({ server: SERVER, userId: "alice" }, "thread:root");
  storage.values.set(draftKey, "half a reply");
  storage.values.set(`aulora/session/${SERVER}`, "synthetic-token");
  return { storage, draftKey };
}

describe("mobile recovery", () => {
  it("groups queued sends and drafts by account and ignores credentials", async () => {
    const { storage } = await seeded();
    const accounts = await collectRecovery(storage);
    expect(accounts.map(({ userId, items }) => [userId, items.map((item) => item.text)])).toEqual([
      ["alice", ["from alice", "half a reply"]],
      ["bob", ["from bob"]],
    ]);
    expect(accounts[0]?.items[1]).toMatchObject({ state: "draft", threadRootId: "root" });
    expect(JSON.stringify(accounts)).not.toContain("synthetic-token");
  });

  it("discards only the exported items of one account", async () => {
    const { storage, draftKey } = await seeded();
    const [alice] = await collectRecovery(storage);
    // Written after the export was read, so neither is part of it.
    await mobileOutboxStore(storage, SERVER, "alice").put(queued("a2", "newer"));
    storage.values.set(draftKey, "half a reply, continued");
    await alice?.discard();
    const left = await collectRecovery(storage);
    expect(left.map(({ userId, items }) => [userId, items.map((item) => item.text)])).toEqual([
      ["alice", ["newer", "half a reply, continued"]],
      ["bob", ["from bob"]],
    ]);
  });

  it("reports unreadable storage instead of an empty list", async () => {
    const storage = { ...disk(), getAllKeys: () => Promise.reject(new Error("locked")) };
    await expect(collectRecovery(storage)).rejects.toThrow("locked");
  });
});

describe("mobile drafts", () => {
  it("survives a restart and clears once empty", async () => {
    const storage = disk();
    const key = draftStorageKey({ server: SERVER, userId: "alice" }, "general");
    const draft = storedDraft(storage, key);
    draft.save("typing");
    await vi.waitFor(async () => {
      expect(await storedDraft(storage, key).load()).toBe("typing");
    });
    draft.save("  ");
    await vi.waitFor(() => {
      expect(storage.values.size).toBe(0);
    });
  });

  it("keeps typing usable when storage fails", async () => {
    const failing = () => Promise.reject(new Error("full"));
    const draft = storedDraft({ getItem: failing, setItem: failing, removeItem: failing }, "key");
    draft.save("text");
    expect(await draft.load()).toBe("");
  });
});
