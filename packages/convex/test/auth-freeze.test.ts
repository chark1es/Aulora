import betterAuthTest from "@convex-dev/better-auth/test";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { components, internal } from "../convex/_generated/api";
import * as authWrites from "../convex/authWrites";
import { envOverrideContext } from "../convex/lib/envOverrides";
import { FROZEN_MESSAGE } from "../convex/lib/freeze";
import { mutation } from "../convex/lib/functions";
import { sealString } from "../convex/lib/sse";
import { newTestWithAccounts, seedWorkspace, type Test } from "./helpers";

/**
 * A Better Auth request that passed the freeze check, then the freeze, then the
 * request's write. The request pauses while it loads the owner's settings,
 * which is after the check and before any write.
 */
const race = vi.hoisted(() => ({ pause: null as null | (() => Promise<void>) }));

vi.mock("../convex/lib/envOverrides", async (importOriginal) => {
  const original = await importOriginal<typeof import("../convex/lib/envOverrides")>();
  return {
    ...original,
    effectiveEnvFromSealed: async (...args: Parameters<typeof original.effectiveEnvFromSealed>) => {
      await race.pause?.();
      return await original.effectiveEnvFromSealed(...args);
    },
  };
});

const SITE = "https://chat.example.com";
const PERSON = { email: "ada@example.com", password: "synthetic-first-password", name: "Ada" };
let nextIp = 1;
let ip = "";

beforeEach(() => {
  vi.stubEnv("SITE_URL", SITE);
  vi.stubEnv("CONVEX_SITE_URL", SITE);
  vi.stubEnv("BETTER_AUTH_SECRET", "synthetic-freeze-secret-for-tests-only");
  ip = `192.0.2.${100 + nextIp++}`;
});
afterEach(() => {
  race.pause = null;
  vi.unstubAllEnvs();
});

async function saveRateLimit(t: Test, limit: string) {
  const key = "AUTH_RATE_LIMIT_MAX";
  await t.run(async (ctx) => {
    await ctx.db.insert("envOverrides", {
      key,
      valueCiphertext: await sealString(envOverrideContext(key), limit),
      updatedAt: Date.now(),
      updatedBy: "owner-1",
    });
  });
}

async function workspace(rateLimit = "500") {
  const t = newTestWithAccounts();
  await seedWorkspace(t);
  await saveRateLimit(t, rateLimit);
  return t;
}

function post(t: Test, path: string, body: object, cookie = "") {
  return t.fetch(`/api/auth/${path}`, {
    method: "POST",
    headers: { "content-type": "application/json", origin: SITE, "x-forwarded-for": ip, cookie },
    body: JSON.stringify(body),
  });
}

function cookies(response: Response): string {
  return response.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
}

async function freeze(t: Test) {
  await t.mutation(internal.bridge.drain, {});
  await t.mutation(internal.bridge.freeze, {});
}

/** Freezes the server between a request's check and its first write. */
async function postAcrossFreeze(t: Test, path: string, body: object, cookie = "") {
  let resume = () => {};
  const paused = new Promise<void>((resolve) => {
    race.pause = () => {
      race.pause = null;
      resolve();
      return new Promise<void>((next) => {
        resume = next;
      });
    };
  });
  const response = post(t, path, body, cookie);
  await paused;
  await freeze(t);
  resume();
  return await response;
}

async function rows(t: Test, model: "user" | "account" | "session") {
  const page = await t.run(
    async (ctx) =>
      await ctx.runQuery(components.betterAuth.adapter.findMany, {
        model,
        paginationOpts: { cursor: null, numItems: 50 },
      }),
  );
  return page.page as Record<string, unknown>[];
}

async function signedUp(t: Test) {
  const response = await post(t, "sign-up/email", PERSON);
  expect(response.status).toBe(200);
  return cookies(response);
}

describe("a Better Auth request that is running when the freeze begins", () => {
  it("cannot sign anyone up", async () => {
    const t = await workspace();
    const response = await postAcrossFreeze(t, "sign-up/email", PERSON);
    expect(response.status).toBe(503);
    expect(await response.text()).toContain("server_frozen");
    expect(await rows(t, "user")).toEqual([]);
    expect(await rows(t, "account")).toEqual([]);
  });

  it("cannot change a password", async () => {
    const t = await workspace();
    const cookie = await signedUp(t);
    const before = await rows(t, "account");
    const change = { currentPassword: PERSON.password, newPassword: "synthetic-second-password" };
    const response = await postAcrossFreeze(t, "change-password", change, cookie);
    expect(response.status).toBe(503);
    expect(await rows(t, "account")).toEqual(before);
  });

  it("cannot delete an account", async () => {
    const t = await workspace();
    const cookie = await signedUp(t);
    const before = await rows(t, "user");
    expect(before).toHaveLength(1);
    const body = { password: PERSON.password };
    const response = await postAcrossFreeze(t, "delete-user", body, cookie);
    expect(response.status).toBe(503);
    expect(await rows(t, "user")).toEqual(before);
  });

  it("works when no freeze begins", async () => {
    const t = await workspace();
    const cookie = await signedUp(t);
    const change = { currentPassword: PERSON.password, newPassword: "synthetic-second-password" };
    expect((await post(t, "change-password", change, cookie)).status).toBe(200);
    const body = { password: "synthetic-second-password" };
    expect((await post(t, "delete-user", body, cookie)).status).toBe(200);
    expect(await rows(t, "user")).toEqual([]);
  });
});

describe("Better Auth writes on a frozen server", () => {
  it("are refused for everything the importer reads", async () => {
    const t = await workspace();
    await freeze(t);
    const where = [{ field: "email", value: PERSON.email }];
    const paginationOpts = { cursor: null, numItems: 10 };
    const gated = internal.authWrites;
    for (const model of ["user", "account", "verification", "twoFactor"]) {
      const writes = [
        t.mutation(gated.create, { input: { model, data: {} } }),
        t.mutation(gated.updateOne, { input: { model, where, update: {} } }),
        t.mutation(gated.updateMany, { input: { model, where, update: {} }, paginationOpts }),
        t.mutation(gated.deleteOne, { input: { model, where } }),
        t.mutation(gated.deleteMany, { input: { model, where }, paginationOpts }),
      ];
      for (const write of await Promise.allSettled(writes)) {
        expect(write.status === "rejected" ? String(write.reason) : model).toContain(
          FROZEN_MESSAGE,
        );
      }
    }
    for (const write of [
      () => t.mutation(gated.create, { input: { model: "session", data: {} } }),
      () => t.mutation(gated.deleteOne, { input: { model: "jwks", where: [] } }),
    ]) {
      await expect(write()).rejects.toThrow(FROZEN_MESSAGE);
    }
  });

  it("still let a session check remove an expired session", async () => {
    const t = await workspace();
    const cookie = await signedUp(t);
    const [session] = await rows(t, "session");
    await t.run(async (ctx) => {
      await ctx.runMutation(components.betterAuth.adapter.updateOne, {
        input: {
          model: "session",
          where: [{ field: "_id", value: session?._id as string }],
          update: { expiresAt: Date.now() - 1000 },
        },
      });
    });
    await freeze(t);
    const response = await t.fetch("/api/auth/get-session", {
      headers: { cookie, "x-forwarded-for": ip },
    });
    expect(response.status).toBe(200);
    expect(await response.json()).toBeNull();
    // The delete went through, so the one permitted write really works.
    expect(await rows(t, "session")).toEqual([]);
  });
});

describe("Better Auth write arguments", () => {
  /** What the library sends when no trigger is set. */
  const unset = undefined as unknown as string;
  const where = [{ field: "identifier", value: "code" }];
  const paginationOpts = { numItems: 200, cursor: null };
  const row = { identifier: "code", value: "first", expiresAt: 1, createdAt: 1, updatedAt: 1 };

  async function values(t: Test) {
    const page = await t.run(
      async (ctx) =>
        await ctx.runQuery(components.betterAuth.adapter.findMany, {
          model: "verification",
          paginationOpts: { cursor: null, numItems: 50 },
        }),
    );
    return (page.page as { readonly value: string }[]).map(({ value }) => value);
  }

  it("may hold unset handles and select, exactly as the library sends them", async () => {
    const t = await workspace();
    const { create, updateOne, updateMany, deleteOne, deleteMany } = internal.authWrites;
    const added = {
      input: { model: "verification", data: row },
      select: undefined as unknown as string[],
      onCreateHandle: unset,
    };
    expect(await t.mutation(create, added)).toMatchObject(row);
    const change = (value: string) => ({
      input: { model: "verification", where, update: { value } },
      onUpdateHandle: unset,
    });
    await t.mutation(updateOne, change("second"));
    expect(await values(t)).toEqual(["second"]);
    await t.mutation(updateMany, { ...change("third"), paginationOpts });
    expect(await values(t)).toEqual(["third"]);
    const removal = { input: { model: "verification", where }, onDeleteHandle: unset };
    await t.mutation(deleteOne, removal);
    expect(await values(t)).toEqual([]);
    await t.mutation(create, added);
    const removed = await t.mutation(deleteMany, { ...removal, paginationOpts });
    expect(removed).toMatchObject({ count: 1 });
    expect(await values(t)).toEqual([]);
  });

  it("refuse a trigger, and store nothing", async () => {
    const t = await workspace();
    const { create, updateOne, updateMany, deleteOne, deleteMany } = internal.authWrites;
    const input = { model: "verification", where, data: row };
    const handle = "function://trigger";
    for (const write of [
      () => t.mutation(create, { input, onCreateHandle: handle }),
      () => t.mutation(updateOne, { input, onUpdateHandle: handle }),
      () => t.mutation(updateMany, { input, paginationOpts, onUpdateHandle: handle }),
      () => t.mutation(deleteOne, { input, onDeleteHandle: handle }),
      () => t.mutation(deleteMany, { input, paginationOpts, onDeleteHandle: handle }),
    ]) {
      await expect(write()).rejects.toThrow("triggers are not supported");
    }
    expect(await values(t)).toEqual([]);
  });

  it("have the same names as the component's, required or not", async () => {
    const source = Object.entries(betterAuthTest.modules).find(([path]) =>
      path.endsWith("/component/adapter.ts"),
    );
    if (source === undefined) throw new Error("Missing the component's adapter");
    const component = (await source[1]()) as Record<string, unknown>;
    const names = (registered: unknown) => {
      const { value } = JSON.parse(
        (registered as { readonly exportArgs: () => string }).exportArgs(),
      ) as { readonly value: Record<string, { readonly optional: boolean }> };
      return Object.entries(value)
        .map(([name, { optional }]) => `${name}${optional ? "?" : ""}`)
        .sort();
    };
    expect(Object.keys(authWrites)).toHaveLength(5);
    for (const [name, write] of Object.entries(authWrites)) {
      expect(names(write), name).toEqual(names(component[name]));
    }
  });
});

describe("session checks on a frozen server", () => {
  it("answer a signed-in reader with the owner's saved settings", async () => {
    const t = await workspace("3");
    const cookie = await signedUp(t);
    await freeze(t);
    const statuses: number[] = [];
    for (let request = 0; request < 4; request++) {
      const response = await t.fetch("/api/auth/get-session", {
        headers: { cookie, "x-forwarded-for": ip },
      });
      statuses.push(response.status);
      if (request === 0) {
        expect(await response.json()).toMatchObject({ user: { email: PERSON.email } });
      }
    }
    // The deployment default of 120 would allow the fourth.
    expect(statuses).toEqual([200, 200, 200, 429]);
  });
});

describe("guarded builders", () => {
  it("accept a handler on its own", async () => {
    const short = mutation(async () => "stored") as unknown as {
      readonly _handler: (ctx: unknown, args: unknown) => Promise<string>;
    };
    const context = (phase: string | null) => ({
      db: { query: () => ({ first: async () => (phase === null ? null : { phase }) }) },
    });
    expect(await short._handler(context(null), {})).toBe("stored");
    await expect(short._handler(context("frozen"), {})).rejects.toThrow(FROZEN_MESSAGE);
  });
});
