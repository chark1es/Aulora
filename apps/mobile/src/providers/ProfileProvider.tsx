import {
  activateProfileInStore,
  activeProfileOf,
  addProfileToStore,
  type ProfileStore,
  readProfileSnapshotSafely,
  removeProfileFromStore,
  type ServerProfile,
  type WellKnown,
} from "@aulora/core";
import AsyncStorage from "@react-native-async-storage/async-storage";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { profileHandoffStore, watchRecoverySnapshot } from "../lib/migration-files";
import { createMobileProfileStore } from "../lib/profiles";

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

export interface ProfileProviderProps {
  /** Injectable for tests; defaults to the AsyncStorage-backed store. */
  readonly store?: ProfileStore;
  readonly children: ReactNode;
}

export function ProfileProvider({ store, children }: ProfileProviderProps) {
  const { store: profileStore, refresh: refreshHandoff } = useMemo(
    () => profileHandoffStore(store ?? createMobileProfileStore(AsyncStorage)),
    [store],
  );
  const [profiles, setProfiles] = useState<readonly ServerProfile[]>([]);
  const [activeId, setActiveId] = useState<string | undefined>(undefined);
  const [ready, setReady] = useState(false);

  const refresh = useCallback(async () => {
    const snapshot = await readProfileSnapshotSafely(profileStore);
    setProfiles(snapshot.profiles);
    setActiveId(snapshot.activeId);
  }, [profileStore]);

  useEffect(() => {
    const controller = new AbortController();
    void (async () => {
      const snapshot = await readProfileSnapshotSafely(profileStore);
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

  // What a 2.0 build reads after it replaces this app.
  useEffect(() => {
    void refreshHandoff();
  }, [refreshHandoff]);
  useEffect(watchRecoverySnapshot, []);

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

  const value = useMemo<ProfileContextValue>(
    () => ({
      store: profileStore,
      profiles,
      activeProfile,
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
