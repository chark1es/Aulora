import type { ClientVersionPolicy } from "./client-version";
import { parseSemver } from "./updates";
import { type FetchWellKnownOptions, fetchWellKnown } from "./well-known";

/** A server of a newer major version, found at the address of a saved workspace. */
export interface MovedServer {
  readonly policy: ClientVersionPolicy;
  readonly version: string;
}

/** How long a server may stay silent before its own address is asked. */
export const MOVED_SERVER_FIRST_LOOK_MS = 5_000;
export const MOVED_SERVER_NEXT_LOOK_MS = 60_000;

/**
 * Asks the address of a saved workspace which version answers there now.
 *
 * A saved workspace keeps the addresses that its server had when it was added.
 * After a move to the next major version the old API address can be gone, and
 * the app would only say that it can’t connect. The workspace’s own address
 * still leads to the server, so it can tell that a newer app is needed.
 *
 * Returns `null` for a server that this app can use.
 *
 * @throws when nothing useful answers.
 */
export async function findMovedServer(
  baseUrl: string,
  currentVersion: string,
  options: FetchWellKnownOptions = {},
): Promise<MovedServer | null> {
  const { version } = await fetchWellKnown(baseUrl, options);
  const theirs = parseSemver(version)?.major ?? 0;
  // A development build is 0.0.0-dev, and every server would be newer.
  const own = parseSemver(currentVersion)?.major ?? 0;
  return own > 0 && theirs > own
    ? { policy: { minClientVersion: `${theirs}.0.0` }, version }
    : null;
}
