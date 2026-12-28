import {
  type RecoveryAccount,
  type RecoveryItem,
  recoveryDraft,
  recoverySend,
} from "@aulora/core/recovery";
import { DRAFT_PREFIX } from "./drafts";

/**
 * Finds unsent work this device still holds, for any account, without a session
 * or a server. See `outbox-store.ts` and `drafts.ts` for the stores it reads.
 */
const OUTBOX_PREFIX = "aulora/outbox/";

export interface RecoveryStorage {
  getAllKeys(): Promise<readonly string[]>;
  getItem(key: string): Promise<string | null>;
  setItem(key: string, value: string): Promise<void>;
  removeItem(key: string): Promise<void>;
}

export interface LocalRecoveryAccount extends RecoveryAccount {
  /** Deletes exactly the items above, unless they changed after they were read. */
  readonly discard: () => Promise<void>;
}

interface Owner {
  readonly server: string;
  readonly userId: string;
  readonly rest: string | undefined;
}

function parseKey(key: string, prefix: string): Owner | null {
  const [server, userId, rest] = key.slice(prefix.length).split("/");
  if (server === undefined || userId === undefined) return null;
  try {
    return {
      server: decodeURIComponent(server),
      userId: decodeURIComponent(userId),
      rest: rest === undefined ? undefined : decodeURIComponent(rest),
    };
  } catch {
    return null;
  }
}

function queuedItems(raw: string): readonly unknown[] {
  const parsed: unknown = JSON.parse(raw);
  return Array.isArray(parsed) ? parsed : [];
}

async function discardQueued(storage: RecoveryStorage, key: string, ids: ReadonlySet<string>) {
  const raw = await storage.getItem(key);
  if (raw === null) return;
  const kept = queuedItems(raw).filter((value) => {
    const item = recoverySend(value);
    return item === null || !ids.has(item.id);
  });
  if (kept.length === 0) await storage.removeItem(key);
  else await storage.setItem(key, JSON.stringify(kept));
}

/** Throws when storage cannot be read, so a caller never mistakes that for empty. */
export async function collectRecovery(
  storage: RecoveryStorage,
): Promise<readonly LocalRecoveryAccount[]> {
  const groups = new Map<
    string,
    { server: string; userId: string; items: RecoveryItem[]; discards: (() => Promise<void>)[] }
  >();
  for (const key of await storage.getAllKeys()) {
    const prefix = [OUTBOX_PREFIX, DRAFT_PREFIX].find((entry) => key.startsWith(entry));
    if (prefix === undefined) continue;
    const owner = parseKey(key, prefix);
    const raw = await storage.getItem(key);
    if (owner === null || raw === null) continue;
    const { server, userId } = owner;
    // The outbox and drafts name the same server; compare them as origins.
    const id = `${server.replace(/\/+$/, "")}\n${userId}`;
    const group = groups.get(id) ?? { server, userId, items: [], discards: [] };
    if (prefix === DRAFT_PREFIX) {
      group.items.push(recoveryDraft(owner.rest ?? null, raw));
      group.discards.push(async () => {
        if ((await storage.getItem(key)) === raw) await storage.removeItem(key);
      });
    } else {
      const items = queuedItems(raw)
        .map(recoverySend)
        .filter((item): item is RecoveryItem => item !== null);
      group.items.push(...items);
      const ids = new Set(items.map((item) => item.id));
      group.discards.push(() => discardQueued(storage, key, ids));
    }
    if (group.items.length > 0) groups.set(id, group);
  }
  return [...groups.values()].map(({ server, userId, items, discards }) => ({
    server,
    userId,
    items,
    discard: async () => {
      for (const discard of discards) await discard();
    },
  }));
}
