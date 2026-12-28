import {
  type ProfileStore,
  profileHandoff,
  readProfileSnapshot,
  recordDebugFailure,
} from "@aulora/core";
import { recoverySnapshot } from "@aulora/core/recovery";
import { invokeDesktopCommand, isDesktop } from "./desktop";
import { asRecoveryAccount, collectRecovery } from "./recovery";

/**
 * Files the desktop shell keeps for a 2.0 client that replaces this one, under
 * `migration/v1` in the app data directory. The browser build has none: 2.0 on
 * the same origin reads the profile keys itself. Import this module only with
 * `import()`, so it stays out of what every browser downloads at startup.
 */

let pending: Promise<void> = Promise.resolve();

/** Writes run one at a time, in order. A failure never fails the profile change. */
export function writeProfileHandoff(store: ProfileStore): Promise<void> {
  pending = pending
    .then(async () => {
      // A failed read throws, so it cannot replace the file with an empty list.
      const handoff = profileHandoff(await readProfileSnapshot(store));
      await invokeDesktopCommand("write_profile_handoff", { handoff });
    })
    .catch((error: unknown) => {
      recordDebugFailure("handoff.profiles", error);
    });
  return pending;
}

/** Copies unsent work into the app data directory; never throws. */
export async function writeRecoverySnapshot(): Promise<void> {
  if (!isDesktop()) return;
  try {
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

/** Refreshes both files at startup, and the unsent work whenever the window is hidden. */
export function startHandoff(store: ProfileStore, signal: AbortSignal): void {
  if (signal.aborted) return;
  void writeProfileHandoff(store);
  void writeRecoverySnapshot();
  document.addEventListener(
    "visibilitychange",
    () => {
      if (document.visibilityState === "hidden") void writeRecoverySnapshot();
    },
    { signal },
  );
}
