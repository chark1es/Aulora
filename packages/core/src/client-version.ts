import { compareSemver, parseSemver } from "./updates";

/**
 * How compatible the running client is with the server's advertised version
 * policy.
 *
 * - `ok`: no required or recommended update.
 * - `recommended`: the client still works but an update is advised.
 * - `required`: the client is older than `minClientVersion` and must update
 *   before it can be used safely against this server.
 */
export type ClientVersionState = "ok" | "recommended" | "required";

/**
 * Version policy advertised by `server.publicConfig`. Both fields are optional
 * and absent by default, so a deployment that does not set them keeps its
 * previous behaviour.
 */
export interface ClientVersionPolicy {
  readonly minClientVersion?: string | null;
  readonly recommendedClientVersion?: string | null;
}

/**
 * Compares two version strings with the same SemVer rules as the workspace
 * updater. Returns `null` when either side is not a parseable version, so a
 * development build with no injected version is never misclassified.
 */
export function compareClientVersions(current: string, reference: string): number | null {
  const left = parseSemver(current);
  const right = parseSemver(reference);
  return left === null || right === null ? null : compareSemver(left, right);
}

/**
 * Resolves the update state for a running client. The required gate wins over
 * the recommended notice; an unparseable version or policy is ignored rather
 * than blocking a client we cannot compare. A newer major version is never just
 * recommended: that app could not open this server any more.
 */
export function clientVersionState(
  currentVersion: string,
  policy: ClientVersionPolicy | null | undefined,
): ClientVersionState {
  const minimum = policy?.minClientVersion?.trim();
  if (minimum !== undefined && minimum.length > 0) {
    const compared = compareClientVersions(currentVersion, minimum);
    if (compared !== null && compared < 0) {
      return "required";
    }
  }
  const recommended = policy?.recommendedClientVersion?.trim();
  if (recommended !== undefined && recommended.length > 0) {
    const compared = compareClientVersions(currentVersion, recommended);
    if (compared !== null && compared < 0 && majorOf(currentVersion) === majorOf(recommended)) {
      return "recommended";
    }
  }
  return "ok";
}

/**
 * Has the apps of 2.x for every system. It is built in, because a server must
 * not decide what people install.
 */
export const NEXT_APPS_PAGE = "https://github.com/chark1es/Aulora/releases/tag/apps-stable";

/**
 * Whether a server asks for the next major version of the app.
 *
 * - `none`: it doesn't.
 * - `waiting`: it is still moving. The new app could not open it yet, and the
 *   operator may still go back.
 * - `ready`: it has moved, so the new app is the one to get.
 */
export type MajorMove = "none" | "waiting" | "ready";

export function majorMove(
  currentVersion: string,
  policy: ClientVersionPolicy | null | undefined,
  serverVersion: string | null | undefined,
): MajorMove {
  const current = majorOf(currentVersion);
  const needed = majorOf(policy?.minClientVersion);
  if (current === null || needed === null || needed <= current) {
    return "none";
  }
  const server = majorOf(serverVersion);
  return server !== null && server < needed ? "waiting" : "ready";
}

function majorOf(version: string | null | undefined): number | null {
  return parseSemver(version ?? "")?.major ?? null;
}
