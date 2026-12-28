// Runs inside the 1.9.1 release's web tests. See `run.sh`.
import { createServerProfile, fetchWellKnown } from "@aulora/core";
import { render, screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { ProfileSession } from "../components/ProfileSession";
import { readSessionToken, writeSessionToken } from "../lib/session-token";

const origin = process.env.LEGACY_ORIGIN as string;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

test.each([
  ["a stale saved session", "synthetic-expired-session"],
  ["no session", null],
])(
  "the real client ends on the update screen with %s",
  async (_case, token) => {
    const requests: string[] = [];
    const realFetch = globalThis.fetch;
    globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
      requests.push(input instanceof Request ? input.url : String(input));
      return realFetch(input, init);
    }) as typeof fetch;
    try {
      const profile = createServerProfile(origin, await fetchWellKnown(origin));
      if (token !== null) writeSessionToken(profile.siteUrl, token);
      render(<ProfileSession profile={profile} />);

      const update = await screen.findByTestId("client-update-required", {}, { timeout: 15_000 });
      expect(update.textContent).toContain("Update required");
      expect(update.textContent).toContain("v2.0.0");
      expect(update.textContent).toContain("v1.9.1");
      await waitFor(() => expect(requests.some((url) => url.includes("/api/auth/"))).toBe(true));
      await waitFor(() => expect(readSessionToken(profile.siteUrl)).toBeNull());

      // No retry loop: once the token is gone, the client stops asking.
      await sleep(2_000);
      const settled = requests.length;
      expect(settled).toBeLessThan(10);
      await sleep(5_000);
      expect(requests.length).toBe(settled);
      expect(screen.getByTestId("client-update-required")).toBeTruthy();
    } finally {
      globalThis.fetch = realFetch;
    }
  },
  40_000,
);
