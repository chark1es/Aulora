/**
 * The oldest systems that the apps of 2.x run on. They need more than 1.x does,
 * and a store or an updater would only fail, or replace this app by one that
 * doesn’t start.
 *
 * The feed of 2.x names its limits, so they can change without a release of
 * 1.x: `"needs": { "ios": { "version": "18.0", "name": "iOS 18" } }`. Desktop
 * reads it in its shell, with the same rules (`oldest_system.rs`).
 */
export const NEXT_APPS_FEED =
  "https://github.com/chark1es/Aulora/releases/download/apps-stable/latest.json";

export type PhoneSystem = "ios" | "android";

interface Limit {
  readonly version: string;
  readonly name: string;
}

/** For a feed that doesn’t say, or can’t be reached. */
const BUILT_IN: Readonly<Record<PhoneSystem, Limit>> = {
  ios: { version: "18.0", name: "iOS 18" },
  android: { version: "10", name: "Android 10" },
};

const LONGEST_NAME = 60;

/**
 * What the 2.x app needs in words, if this phone’s system is older, otherwise
 * `null`. An unknown version is `null` too: a phone’s system refuses an app that
 * needs more, and the old one stays.
 */
export function nextAppNeeds(system: PhoneSystem, version: string, feed?: unknown): string | null {
  const limit = announced(system, feed) ?? BUILT_IN[system];
  const own = numbers(version);
  const oldest = numbers(limit.version);
  return own !== null && oldest !== null && isOlder(own, oldest) ? limit.name : null;
}

function announced(system: PhoneSystem, feed: unknown): Limit | null {
  const entry = field(field(feed, "needs"), system);
  const version = field(entry, "version");
  const name = field(entry, "name");
  if (typeof version !== "string" || typeof name !== "string" || numbers(version) === null) {
    return null;
  }
  const trimmed = name.trim();
  return trimmed.length > 0 && trimmed.length <= LONGEST_NAME ? { version, name: trimmed } : null;
}

function field(value: unknown, key: string): unknown {
  return typeof value === "object" && value !== null && Object.hasOwn(value, key)
    ? (value as Record<string, unknown>)[key]
    : undefined;
}

function numbers(version: string): number[] | null {
  const text = version.trim();
  return /^\d{1,6}(\.\d{1,6}){0,3}$/.test(text) ? text.split(".").map(Number) : null;
}

function isOlder(own: readonly number[], oldest: readonly number[]): boolean {
  for (let index = 0; index < Math.max(own.length, oldest.length); index += 1) {
    const difference = (own[index] ?? 0) - (oldest[index] ?? 0);
    if (difference !== 0) return difference < 0;
  }
  return false;
}
