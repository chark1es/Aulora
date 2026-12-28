/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import {
  activateProfileInStore,
  activeProfileOf,
  addProfileToStore,
  observeProfileStore,
  type ProfileStore,
  readProfileSnapshot,
  recordDebugFailure,
  removeProfileFromStore,
  type ServerProfile,
  type WellKnown,
  webLocalStorageStore,
} from "@aulora/core";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { isDesktop } from "../lib/desktop";
import { setActiveServerBaseUrl } from "../lib/public-origin";

export interface ProfileContextValue {
  readonly store: ProfileStore;
  readonly profiles: readonly ServerProfile[];
  readonly activeProfile?: ServerProfile;
  readonly ready: boolean;
  /** Saves a validated well-known document as a profile and makes it active. */
  readonly addProfile: (_baseUrl: string, _wellKnown: WellKnown) => Promise<ServerProfile>;
  readonly setActive: (_id: string) => Promise<void>;
  readonly remove: (_id: string) => Promise<void>;
  readonly refresh: () => Promise<void>;
}

const ProfileContext = createContext<ProfileContextValue | null>(null);

/** Loaded on desktop only, so a browser never downloads it. Never rejects. */
function loadHandoff() {
  return import("../lib/desktop-handoff").catch((error: unknown) => {
    recordDebugFailure("handoff.load", error);
    return undefined;
  });
}

/** On desktop, every profile change also refreshes what a 2.0 client will read. */
function withDesktopHandoff(store: ProfileStore): ProfileStore {
  if (!isDesktop()) return store;
  return observeProfileStore(store, async () => {
    await (await loadHandoff())?.writeProfileHandoff(store);
  });
}

function startDesktopHandoff(store: ProfileStore): (() => void) | undefined {
  if (!isDesktop()) return undefined;
  const controller = new AbortController();
  void loadHandoff().then((handoff) => {
    handoff?.startHandoff(store, controller.signal);
  });
  return () => {
    controller.abort();
  };
}

export interface ProfileProviderProps {
  /** Injectable for tests; defaults to the browser localStorage store. */
  readonly store?: ProfileStore;
  readonly children: ReactNode;
}

export function ProfileProvider({ store, children }: ProfileProviderProps) {
  const profileStore = useMemo(() => withDesktopHandoff(store ?? webLocalStorageStore()), [store]);
  const [profiles, setProfiles] = useState<readonly ServerProfile[]>([]);
  const [activeId, setActiveId] = useState<string | undefined>(undefined);
  const [ready, setReady] = useState(false);

  const refresh = useCallback(async () => {
    const snapshot = await readProfileSnapshot(profileStore);
    setProfiles(snapshot.profiles);
    setActiveId(snapshot.activeId);
  }, [profileStore]);

  useEffect(() => {
    const controller = new AbortController();
    void (async () => {
      const snapshot = await readProfileSnapshot(profileStore);
      if (controller.signal.aborted) {
        return;
      }
      setProfiles(snapshot.profiles);
      setActiveId(snapshot.activeId);
      setReady(true);
    })();
    return () => {
      controller.abort();
    };
  }, [profileStore]);

  useEffect(() => startDesktopHandoff(profileStore), [profileStore]);

  const addProfile = useCallback(
    async (baseUrl: string, wellKnown: WellKnown) => {
      const profile = await addProfileToStore(profileStore, baseUrl, wellKnown);
      await refresh();
      return profile;
    },
    [profileStore, refresh],
  );

  const setActive = useCallback(
    async (id: string) => {
      await activateProfileInStore(profileStore, id);
      setActiveId(id);
    },
    [profileStore],
  );

  const remove = useCallback(
    async (id: string) => {
      await removeProfileFromStore(profileStore, id);
      await refresh();
    },
    [profileStore, refresh],
  );

  const activeProfile = useMemo(() => activeProfileOf(profiles, activeId), [profiles, activeId]);

  // Shared links must name the workspace, not the desktop shell's own origin.
  useEffect(() => {
    setActiveServerBaseUrl(activeProfile?.baseUrl);
  }, [activeProfile]);

  const value = useMemo<ProfileContextValue>(
    () => ({
      store: profileStore,
      profiles,
      ...(activeProfile !== undefined ? { activeProfile } : {}),
      ready,
      addProfile,
      setActive,
      remove,
      refresh,
    }),
    [profileStore, profiles, activeProfile, ready, addProfile, setActive, remove, refresh],
  );

  return <ProfileContext.Provider value={value}>{children}</ProfileContext.Provider>;
}

/** Reads the profile context; throws when used outside a {@link ProfileProvider}. */
export function useProfiles(): ProfileContextValue {
  const value = useContext(ProfileContext);
  if (value === null) {
    throw new Error("useProfiles must be used within a ProfileProvider.");
  }
  return value;
}
