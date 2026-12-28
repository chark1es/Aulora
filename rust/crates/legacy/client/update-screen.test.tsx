// Runs inside the 1.9.1 release's web tests. See `run.sh`.
import { createServerProfile, fetchWellKnown, webLocalStorageStore } from "@aulora/core";
import { RouterProvider } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { readSessionToken, writeSessionToken } from "../lib/session-token";
import { router } from "../router";

const origin = process.env.LEGACY_ORIGIN as string;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

test.each([
  ["a stale saved session", "synthetic-expired-session"],
  ["no session", null],
])(
  "the whole app opens a saved workspace on the update screen with %s",
  async (_case, token) => {
    const requests: string[] = [];
    const realFetch = globalThis.fetch;
    globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
      requests.push(input instanceof Request ? input.url : String(input));
      return realFetch(input, init);
    }) as typeof fetch;
    try {
      const profile = createServerProfile(origin, await fetchWellKnown(origin));
      // As left behind by an earlier visit: the app skips Connect and reuses its URLs.
      const profiles = webLocalStorageStore();
      await profiles.add(profile);
      await profiles.setActive(profile.id);
      if (token !== null) writeSessionToken(profile.siteUrl, token);
      render(<RouterProvider router={router} />);

      const update = await screen.findByTestId("client-update-required", {}, { timeout: 30_000 });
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
  60_000,
);
