import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ClientVersionRequired } from "../components/ClientVersionGate";
import RecoveryDialog from "../components/RecoveryDialog";
import { writeDraft } from "../lib/drafts";
import { collectRecovery } from "../lib/recovery";
import { storageScope } from "../lib/storage-scope";

const SCOPE = storageScope("https://chat.example.com", "alice");

/** Just enough IndexedDB for the recovery reader: list, read and delete rows. */
function stubDatabases(databases: Record<string, Map<string, unknown>>) {
  const open = (name: string) => {
    const rows = databases[name] ?? new Map<string, unknown>();
    const request: { result?: unknown; onsuccess?: () => void } = {};
    const store = {
      getAllKeys: () => ({ result: [...rows.keys()] }),
      getAll: () => {
        const read: { result: unknown[]; onsuccess?: () => void } = { result: [...rows.values()] };
        queueMicrotask(() => read.onsuccess?.());
        return read;
      },
      delete: (key: string) => rows.delete(key),
    };
    request.result = {
      objectStoreNames: { contains: () => true },
      close: () => undefined,
      transaction: () => {
        const transaction: { objectStore: () => unknown; oncomplete?: () => void } = {
          objectStore: () => store,
        };
        setTimeout(() => transaction.oncomplete?.(), 0);
        return transaction;
      },
    };
    queueMicrotask(() => request.onsuccess?.());
    return request;
  };
  vi.stubGlobal("indexedDB", {
    open,
    databases: () => Promise.resolve(Object.keys(databases).map((name) => ({ name }))),
  });
  return databases;
}

function queued(id: string, text: string) {
  return { id, channelId: "general", text, createdAt: 1, attempts: 1, status: "pending" };
}

beforeEach(() => {
  localStorage.clear();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("collectRecovery", () => {
  it("separates accounts and leaves legacy data unassigned", async () => {
    writeDraft(`${SCOPE}:general`, "a draft");
    writeDraft(`${SCOPE}:thread:root`, "a reply");
    localStorage.setItem("aulora.draft.v1:general", "old draft");
    localStorage.setItem(`aulora.storage.legacy-recovery.v1:${SCOPE}`, '["old queue"]');
    localStorage.setItem("aulora.session.v1", "synthetic-token");
    stubDatabases({
      [`aulora-outbox:${SCOPE}`]: new Map([["s1", queued("s1", "unsent")]]),
      "aulora-outbox": new Map([["s0", queued("s0", "older")]]),
      "aulora-search:x": new Map([["m", { text: "not mine" }]]),
    });
    const { accounts, incomplete } = await collectRecovery();
    expect(incomplete).toBe(false);
    const found = Object.fromEntries(
      accounts.map(({ userId, entries }) => [
        userId ?? "unassigned",
        entries.map((entry) => entry.item.text).sort(),
      ]),
    );
    expect(found).toEqual({
      alice: ["a draft", "a reply", "unsent"],
      unassigned: ["old draft", "old queue", "older"],
    });
    expect(accounts.find((account) => account.userId === "alice")?.server).toBe(
      "https://chat.example.com",
    );
  });

  it("says when the browser cannot list its databases", async () => {
    vi.stubGlobal("indexedDB", { open: vi.fn() });
    expect((await collectRecovery()).incomplete).toBe(true);
  });
});

describe("recovery export", () => {
  it("is offered on the mandatory update screen without a session", async () => {
    render(<ClientVersionRequired policy={{ minClientVersion: "2.0.0" }} />);
    await userEvent.click(screen.getByRole("button", { name: "Export unsent messages" }));
    expect(await screen.findByText(/There are no unsent messages/)).toBeInTheDocument();
  });

  it("saves a file, sends nothing and keeps the originals until confirmed", async () => {
    const user = userEvent.setup();
    writeDraft(`${SCOPE}:general`, "a draft");
    const databases = stubDatabases({
      [`aulora-outbox:${SCOPE}`]: new Map([["s1", queued("s1", "unsent")]]),
    });
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    const createObjectURL = vi.fn(() => "blob:synthetic");
    vi.stubGlobal("URL", Object.assign(URL, { createObjectURL, revokeObjectURL: vi.fn() }));
    let download = "";
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      download = this.download;
    });

    render(<RecoveryDialog onClose={() => undefined} />);
    expect(await screen.findByText(/1 unsent message and 1 draft/)).toBeInTheDocument();
    expect(screen.getByText(/may already have arrived/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save file" }));
    expect(await screen.findByText(/Your originals are still here/)).toBeInTheDocument();
    expect(download).toMatch(/^aulora-recovery-\d{4}-\d{2}-\d{2}\.zip$/);
    expect(localStorage.getItem(`aulora.draft.v2:${SCOPE}:general`)).toBe("a draft");
    expect(databases[`aulora-outbox:${SCOPE}`]?.size).toBe(1);

    await user.click(screen.getByRole("button", { name: "Remove from this device" }));
    await user.click(screen.getByRole("button", { name: "Remove originals" }));
    await waitFor(() => {
      expect(databases[`aulora-outbox:${SCOPE}`]?.size).toBe(0);
    });
    expect(localStorage.getItem(`aulora.draft.v2:${SCOPE}:general`)).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});
