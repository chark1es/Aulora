import { NEXT_APPS_FEED, nextAppNeeds, type PhoneSystem } from "@aulora/core";
import { useEffect, useState } from "react";
import { Platform } from "react-native";

function phone(): { readonly system: PhoneSystem; readonly version: string } {
  // On Android `Version` is the API level, which nobody knows by heart.
  return Platform.OS === "android"
    ? { system: "android", version: String(Platform.constants.Release) }
    : { system: "ios", version: String(Platform.Version) };
}

/**
 * What the 2.x app needs, if this phone is too old for it. It asks the feed of
 * 2.x only once a server has moved there, and the built-in limits count until
 * that has answered.
 */
export function useNextAppNeeds(moved: boolean): string | null {
  const [feed, setFeed] = useState<unknown>(null);
  useEffect(() => {
    if (!moved) return undefined;
    const request = new AbortController();
    fetch(NEXT_APPS_FEED, { signal: request.signal })
      .then(async (response) => {
        if (response.ok) setFeed(await response.json());
      })
      .catch(() => undefined);
    return () => {
      request.abort();
    };
  }, [moved]);
  if (!moved) return null;
  const { system, version } = phone();
  return nextAppNeeds(system, version, feed);
}
