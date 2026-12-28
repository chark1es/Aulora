import { describe, expect, it, vi } from "vitest";
import { findMovedServer } from "../src/moved-server";

const ADDRESS = "https://chat.example.com";

function server(version: string) {
  const document = {
    name: "Acme",
    version,
    apiVersion: 1,
    convexUrl: ADDRESS,
    siteUrl: ADDRESS,
    iconSeed: "acme",
    auth: { local: { enabled: true, signup: false }, providers: [] },
  };
  return vi.fn(async () => Response.json(document)) as unknown as typeof fetch;
}

describe("findMovedServer", () => {
  it("finds a server that has moved to the next major version", async () => {
    const fetchImpl = server("2.1.3");
    expect(await findMovedServer(ADDRESS, "1.9.2", { fetchImpl })).toEqual({
      policy: { minClientVersion: "2.0.0" },
      version: "2.1.3",
    });
    expect(fetchImpl).toHaveBeenCalledWith(
      `${ADDRESS}/.well-known/aulora.json`,
      expect.anything(),
    );
  });

  it("finds nothing at a server that this app can use", async () => {
    for (const version of ["1.0.0", "1.9.2", "1.10.0", "development"]) {
      const fetchImpl = server(version);
      expect(await findMovedServer(ADDRESS, "1.9.2", { fetchImpl })).toBeNull();
    }
  });

  it("leaves development builds alone, which have no version", async () => {
    for (const current of ["0.0.0-dev", ""]) {
      const fetchImpl = server("1.9.2");
      expect(await findMovedServer(ADDRESS, current, { fetchImpl })).toBeNull();
    }
  });

  it("fails when something else answers", async () => {
    const fetchImpl = vi.fn(async () => new Response("<html>")) as unknown as typeof fetch;
    await expect(findMovedServer(ADDRESS, "1.9.2", { fetchImpl })).rejects.toThrow();
  });
});
