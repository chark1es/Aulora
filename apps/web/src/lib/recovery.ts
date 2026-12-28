import {
  type RecoveryAccount,
  type RecoveryItem,
  recoveryDraft,
  recoverySend,
} from "@aulora/core/recovery";
import { dismissLegacyRecovery, legacyRecovery } from "./legacy-storage";

/**
 * Finds unsent work this browser or desktop app still holds, for any account,
 * without a session or a server. See `outbox-store.ts`, `drafts.ts` and
 * `legacy-storage.ts` for the stores it reads.
 */

const DRAFTS = "aulora.draft.v2:";
const LEGACY_DRAFTS = "aulora.draft.v1:";
const LEGACY_RECOVERY = "aulora.storage.legacy-recovery.v1:";
const OUTBOX = "aulora-outbox";
const OUTBOX_STORE = "sends";

export interface LocalRecoveryItem {
  readonly item: RecoveryItem;
  /** Deletes this item from the device, unless it changed after it was read. */
  readonly discard: () => Promise<void>;
}

export interface LocalRecoveryAccount {
  readonly server: string | null;
  readonly userId: string | null;
  readonly entries: readonly LocalRecoveryItem[];
}

export interface LocalRecovery {
  readonly accounts: readonly LocalRecoveryAccount[];
  /** True when a store could not be read, so the list may be short. */
  readonly incomplete: boolean;
}

interface StoredRow {
  readonly key: IDBValidKey;
  readonly value: unknown;
}

function openExisting(name: string): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(name);
    request.onsuccess = () => {
      resolve(request.result);
    };
    request.onerror = () => {
      reject(request.error ?? new Error("Could not open the unsent message store"));
    };
  });
}

/** Opens and closes its own connection: a kept one would block a later cleanup. */
async function withStore<T>(
  name: string,
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore, done: (value: T) => void) => void,
  empty: T,
): Promise<T> {
  const database = await openExisting(name);
  try {
    if (!database.objectStoreNames.contains(OUTBOX_STORE)) return empty;
    return await new Promise<T>((resolve, reject) => {
      let result = empty;
      const transaction = database.transaction(OUTBOX_STORE, mode);
      transaction.oncomplete = () => {
        resolve(result);
      };
      transaction.onerror = transaction.onabort = () => {
        reject(transaction.error ?? new Error("Could not read the unsent message store"));
      };
      run(transaction.objectStore(OUTBOX_STORE), (value) => {
        result = value;
      });
    });
  } finally {
    database.close();
  }
}

function readRows(name: string): Promise<readonly StoredRow[]> {
  return withStore<readonly StoredRow[]>(
    name,
    "readonly",
    (store, done) => {
      const keys = store.getAllKeys();
      const values = store.getAll();
      values.onsuccess = () => {
        done(keys.result.map((key, index) => ({ key, value: values.result[index] })));
      };
    },
    [],
  );
}

function deleteRow(name: string, key: IDBValidKey): Promise<void> {
  return withStore<undefined>(name, "readwrite", (store) => store.delete(key), undefined);
}

/** Splits `<origin>:<user>` as `storageScope` builds it; both parts are encoded. */
function parseScope(scope: string): { readonly server: string; readonly userId: string } | null {
  const [server, userId, ...rest] = scope.split(":");
  if (server === undefined || userId === undefined || rest.length > 0) return null;
  try {
    return { server: decodeURIComponent(server), userId: decodeURIComponent(userId) };
  } catch {
    return null;
  }
}

function storageKeys(): string[] {
  return Array.from({ length: localStorage.length }, (_, index) => localStorage.key(index)).filter(
    (key): key is string => key !== null,
  );
}

class Collector {
  private readonly groups = new Map<string, LocalRecoveryItem[]>();

  /** `scope` is null for data from before accounts were separated. */
  add(scope: string | null, entry: LocalRecoveryItem): void {
    const key = scope !== null && parseScope(scope) !== null ? scope : "";
    this.groups.set(key, [...(this.groups.get(key) ?? []), entry]);
  }

  accounts(): LocalRecoveryAccount[] {
    return [...this.groups]
      .sort(([left], [right]) => right.localeCompare(left))
      .map(([scope, entries]) => {
        const owner = parseScope(scope);
        return { server: owner?.server ?? null, userId: owner?.userId ?? null, entries };
      });
  }
}

function collectDrafts(found: Collector): void {
  for (const key of storageKeys()) {
    const legacy = key.startsWith(LEGACY_DRAFTS);
    if (!legacy && !key.startsWith(DRAFTS)) continue;
    const text = localStorage.getItem(key);
    if (text === null || text.trim().length === 0) continue;
    const discard = () => {
      if (localStorage.getItem(key) === text) localStorage.removeItem(key);
      return Promise.resolve();
    };
    if (legacy) {
      found.add(null, { item: recoveryDraft(key.slice(LEGACY_DRAFTS.length), text), discard });
      continue;
    }
    const [server = "", userId = "", ...target] = key.slice(DRAFTS.length).split(":");
    found.add(`${server}:${userId}`, { item: recoveryDraft(target.join(":"), text), discard });
  }
}

/** Text an earlier update set aside. Its account is unknown, so it is never assigned. */
function collectLegacyNotices(found: Collector): void {
  for (const key of storageKeys()) {
    if (!key.startsWith(LEGACY_RECOVERY)) continue;
    const scope = key.slice(LEGACY_RECOVERY.length);
    legacyRecovery(scope).forEach((text, index) => {
      found.add(null, {
        item: { ...recoveryDraft(null, text), id: `legacy:${index}`, state: "uncertain" },
        discard: () => {
          dismissLegacyRecovery(scope);
          return Promise.resolve();
        },
      });
    });
  }
}

async function collectQueues(found: Collector): Promise<boolean> {
  if (typeof indexedDB === "undefined") return true;
  // Older browsers cannot list databases, so their queues cannot be found here.
  if (typeof indexedDB.databases !== "function") return false;
  let complete = true;
  for (const { name } of await indexedDB.databases()) {
    if (name !== OUTBOX && name?.startsWith(`${OUTBOX}:`) !== true) continue;
    const scope = name === OUTBOX ? null : name.slice(OUTBOX.length + 1);
    try {
      for (const { key, value } of await readRows(name)) {
        const item = recoverySend(value);
        if (item !== null) found.add(scope, { item, discard: () => deleteRow(name, key) });
      }
    } catch {
      complete = false;
    }
  }
  return complete;
}

export async function collectRecovery(): Promise<LocalRecovery> {
  const found = new Collector();
  let complete = true;
  try {
    collectDrafts(found);
    collectLegacyNotices(found);
  } catch {
    complete = false;
  }
  try {
    complete = (await collectQueues(found)) && complete;
  } catch {
    complete = false;
  }
  return { accounts: found.accounts(), incomplete: !complete };
}

export function asRecoveryAccount(account: LocalRecoveryAccount): RecoveryAccount {
  return {
    server: account.server,
    userId: account.userId,
    items: account.entries.map((entry) => entry.item),
  };
}
