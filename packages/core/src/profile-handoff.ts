/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import { type ProfileSnapshot, type ProfileStore, readProfileSnapshot } from "./profiles";
import { tryNormalizeServerUrl } from "./server-url";

/**
 * The saved workspaces a 2.0 client reads once after it replaces this app, from
 * `migration/v1/profiles.json` in the app's private data directory. Paths for
 * each system are in `docs/rust-redesign/client-handoff.md`.
 *
 * It holds addresses, names and the selection only. The person signs in again,
 * and 2.0 asks each address for its own endpoints.
 */
export interface ProfileHandoff {
  readonly format: "aulora-profile-handoff";
  readonly version: 1;
  readonly activeAddress: string | null;
  readonly profiles: readonly { readonly address: string; readonly name: string }[];
}

export function profileHandoff({ profiles, activeId }: ProfileSnapshot): ProfileHandoff {
  const kept = profiles.flatMap((profile) => {
    // Also drops an address with embedded credentials, which cannot normalize.
    const address = tryNormalizeServerUrl(profile.baseUrl);
    return address === null ? [] : [{ id: profile.id, address, name: profile.name }];
  });
  return {
    format: "aulora-profile-handoff",
    version: 1,
    activeAddress: kept.find((profile) => profile.id === activeId)?.address ?? null,
    profiles: kept.map(({ address, name }) => ({ address, name })),
  };
}

export interface ProfileHandoffStore {
  /** The same store; every change also refreshes the handoff file. */
  readonly store: ProfileStore;
  /** Writes the current profiles. Call once at startup. */
  readonly refresh: () => Promise<void>;
}

/** The same store, calling `changed` after every successful change. */
export function observeProfileStore(
  store: ProfileStore,
  changed: () => Promise<void>,
): ProfileStore {
  const after = async (change: Promise<void>) => {
    await change;
    await changed();
  };
  return {
    list: () => store.list(),
    get: (id) => store.get(id),
    getActive: () => store.getActive(),
    add: (profile) => after(store.add(profile)),
    remove: (id) => after(store.remove(id)),
    setActive: (id) => after(store.setActive(id)),
  };
}

/**
 * Keeps the handoff file in step with a profile store. Writes run one at a time
 * in order, and a failure never fails the profile change itself.
 */
export function withProfileHandoff(
  store: ProfileStore,
  write: (_handoff: ProfileHandoff) => Promise<void>,
  onError: (_error: unknown) => void,
): ProfileHandoffStore {
  let pending = Promise.resolve();
  const refresh = () => {
    // A failed read throws here, so it cannot replace the file with an empty list.
    pending = pending
      .then(async () => write(profileHandoff(await readProfileSnapshot(store))))
      .catch(onError);
    return pending;
  };
  return { refresh, store: observeProfileStore(store, refresh) };
}
