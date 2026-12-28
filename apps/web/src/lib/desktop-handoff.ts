import {
  type ProfileHandoffStore,
  type ProfileStore,
  recordDebugFailure,
  withProfileHandoff,
} from "@aulora/core";
import { invokeDesktopCommand, isDesktop } from "./desktop";

/**
 * Files the desktop shell keeps for a 2.0 client that replaces this one, under
 * `migration/v1` in the app data directory. The browser build has none: 2.0 on
 * the same origin reads the profile keys itself.
 */
export function profileHandoffStore(store: ProfileStore): ProfileHandoffStore {
  if (!isDesktop()) {
    return { store, refresh: () => Promise.resolve() };
  }
  return withProfileHandoff(
    store,
    async (handoff) => {
      await invokeDesktopCommand("write_profile_handoff", { handoff });
    },
    (error) => {
      recordDebugFailure("handoff.profiles", error);
    },
  );
}

/** Copies unsent work into the app data directory; never throws. */
export async function writeRecoverySnapshot(): Promise<void> {
  if (!isDesktop()) return;
  try {
    const [{ recoverySnapshot }, { asRecoveryAccount, collectRecovery }] = await Promise.all([
      import("@aulora/core/recovery"),
      import("./recovery"),
    ]);
    const { accounts, incomplete } = await collectRecovery();
    // A partial read must not replace a complete earlier copy.
    if (incomplete) return;
    await invokeDesktopCommand("write_recovery_snapshot", {
      snapshot: recoverySnapshot(accounts.map(asRecoveryAccount)),
    });
  } catch (error) {
    recordDebugFailure("handoff.recovery", error);
  }
}

/** Refreshes the copy at startup and whenever the window is hidden or closed. */
export function watchRecoverySnapshot(): () => void {
  if (!isDesktop()) return () => undefined;
  const onVisibility = () => {
    if (document.visibilityState === "hidden") void writeRecoverySnapshot();
  };
  document.addEventListener("visibilitychange", onVisibility);
  void writeRecoverySnapshot();
  return () => {
    document.removeEventListener("visibilitychange", onVisibility);
  };
}
