import AsyncStorage from "@react-native-async-storage/async-storage";
import { createContext, useContext, useMemo } from "react";

/**
 * Composer drafts, kept on this device per server and account like the outbox.
 * They survive a restart and can be exported before the app is replaced.
 */
export const DRAFT_PREFIX = "aulora/draft/";

export interface DraftScope {
  readonly server: string;
  readonly userId: string;
}

export const DraftScopeContext = createContext<DraftScope | null>(null);

export function draftStorageKey(scope: DraftScope, key: string): string {
  return DRAFT_PREFIX + [scope.server, scope.userId, key].map(encodeURIComponent).join("/");
}

export interface ComposerDraft {
  readonly load: () => Promise<string>;
  readonly save: (_text: string) => void;
}

interface Storage {
  getItem(key: string): Promise<string | null>;
  setItem(key: string, value: string): Promise<void>;
  removeItem(key: string): Promise<void>;
}

/** Storage failures leave the draft in memory; they never interrupt typing. */
export function storedDraft(storage: Storage, storageKey: string): ComposerDraft {
  let pending: Promise<unknown> = Promise.resolve();
  return {
    load: async () => (await storage.getItem(storageKey).catch(() => null)) ?? "",
    save: (text) => {
      pending = pending
        .then(() =>
          text.trim().length === 0
            ? storage.removeItem(storageKey)
            : storage.setItem(storageKey, text),
        )
        .catch(() => undefined);
    },
  };
}

/** The draft for a channel id or `thread:<root id>`; undefined outside a session. */
export function useComposerDraft(key: string): ComposerDraft | undefined {
  const scope = useContext(DraftScopeContext);
  return useMemo(
    () => (scope === null ? undefined : storedDraft(AsyncStorage, draftStorageKey(scope, key))),
    [scope, key],
  );
}
