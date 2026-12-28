import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import betterAuthTest from "@convex-dev/better-auth/test";
import { type FunctionReference, getFunctionName } from "convex/server";
import { ConvexError } from "convex/values";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { internal } from "../convex/_generated/api";
import { createAuth } from "../convex/auth";
import crons from "../convex/crons";
import http from "../convex/http";
import { authReadAllowedWhileFrozen, FROZEN_MESSAGE } from "../convex/lib/freeze";
import { newTestWithAccounts, seedWorkspace } from "./helpers";
import { modules } from "./setup";

/**
 * Finds every way to write or start work and proves that a frozen server
 * refuses it. A failure here means a new function, route, endpoint or component
 * skips the freeze. Build it with `convex/lib/functions.ts`. Add it to a list
 * below only if it must work during the freeze and stores nothing.
 */

const SITE = "https://chat.example.com";

const OPEN_FUNCTIONS = [
  // The freeze's own controls. Internal, so they need the admin key.
  "bridge:drain",
  "bridge:endCalls",
  "bridge:freeze",
  "bridge:holdJobs",
  "bridge:pauseJobs",
  "bridge:scanJobs",
  "bridge:unfreeze",
  // Reads that Convex only allows in an action.
  "encryptionKeys:prime",
  "files:download",
];

const OPEN_ROUTES = [
  "GET /.well-known/aulora.json",
  "GET /.well-known/openid-configuration",
  "GET /files/download",
];

const OPEN_AUTH_ENDPOINTS = [
  "GET /convex/.well-known/openid-configuration",
  "GET /convex/jwks",
  "GET /convex/token",
  "GET /get-session",
];

interface WritingFunction {
  readonly isMutation?: true;
  readonly isAction?: true;
  readonly _handler: (ctx: unknown, args: unknown) => unknown;
}

function isWritingFunction(value: unknown): value is WritingFunction {
  return typeof value === "function" && ("isMutation" in value || "isAction" in value);
}

/** Every mutation and action, named as the scheduler and crons name them. */
async function writingFunctions(): Promise<Map<string, WritingFunction>> {
  const found = new Map<string, WritingFunction>();
  for (const [path, load] of Object.entries(modules)) {
    const file = path.replace("../convex/", "");
    // Convex ignores a file with a second dot, such as `convex.config.ts`.
    if (file.startsWith("_generated/") || file.split(".").length > 2) continue;
    for (const [name, value] of Object.entries((await load()) as Record<string, unknown>)) {
      if (isWritingFunction(value)) found.set(`${file.replace(/\.ts$/, "")}:${name}`, value);
    }
  }
  return found;
}

/** Answers only the freeze check, so a handler that gets past it cannot succeed quietly. */
const FROZEN_CONTEXT = {
  db: {
    query: (table: string) => {
      if (table !== "bridgeFreeze") throw new Error(`reached ${table}`);
      return { first: () => Promise.resolve({ _id: "freeze", phase: "frozen", frozenAt: 1 }) };
    },
  },
  runQuery: () => Promise.resolve("frozen"),
};

type Outcome = "refused" | "deferred" | "open";

/** `deferred` means that all it did was to schedule itself again. */
async function outcomeWhileFrozen(name: string, target: WritingFunction): Promise<Outcome> {
  const scheduled: string[] = [];
  const scheduler = {
    runAfter: (_delay: number, reference: FunctionReference<"action", "internal">) => {
      scheduled.push(getFunctionName(reference));
      return Promise.resolve("job");
    },
  };
  try {
    await target._handler({ ...FROZEN_CONTEXT, scheduler }, {});
    return scheduled.length === 1 && scheduled[0] === name ? "deferred" : "open";
  } catch (error) {
    return error instanceof ConvexError && error.data === FROZEN_MESSAGE ? "refused" : "open";
  }
}

const CONVEX_ROOT = fileURLToPath(new URL("../convex", import.meta.url));

/** The app's source files by path, without generated code. */
function sources(): [file: string, text: string][] {
  return readdirSync(CONVEX_ROOT, { recursive: true, encoding: "utf8" })
    .map((file) => file.replaceAll("\\", "/"))
    .filter((file) => file.endsWith(".ts") && !file.startsWith("_generated/"))
    .map((file) => [file, readFileSync(join(CONVEX_ROOT, file), "utf8")]);
}

beforeEach(() => {
  vi.stubEnv("SITE_URL", SITE);
  vi.stubEnv("CONVEX_SITE_URL", SITE);
  vi.stubEnv("BETTER_AUTH_SECRET", "synthetic-freeze-secret-for-tests-only");
});
afterEach(() => {
  vi.unstubAllEnvs();
});

describe("frozen server", () => {
  it("refuses every mutation and action outside the list", async () => {
    const functions = await writingFunctions();
    // Guards the discovery itself: it must find the app, not an empty folder.
    expect(functions.size).toBeGreaterThan(250);
    expect([...functions.keys()]).toContain("messages:send");
    const open: string[] = [];
    for (const [name, target] of functions) {
      if ((await outcomeWhileFrozen(name, target)) === "open") open.push(name);
    }
    expect(open.sort()).toEqual(OPEN_FUNCTIONS);
  });

  it("defers every action the scheduler starts, so none is lost or cut short", async () => {
    const functions = await writingFunctions();
    const deferred: string[] = [];
    for (const [name, target] of functions) {
      if ((await outcomeWhileFrozen(name, target)) === "deferred") deferred.push(name);
    }
    const calls = /\bscheduler\s*\.run(?:After|At)\([^;]*?\binternal\.(\w+)\.(\w+)/g;
    const scheduled = sources().flatMap(([, text]) =>
      [...text.matchAll(calls)].map(([, module, name]) => `${module}:${name}`),
    );
    expect(scheduled).toContain("messages:continueThreadMentions");
    const actions = scheduled.filter((name) => functions.get(name)?.isAction === true);
    // A cron repeats the licence check every 30 minutes, so losing one is harmless.
    const expected = new Set(actions.filter((name) => name !== "licenseActions:refresh"));
    expect(deferred.sort()).toEqual([...expected].sort());
    // From a cron, such an action would leave a job behind on every run.
    const crontab = Object.values(crons.crons).map((cron) => cron.name);
    expect(crontab.filter((name) => deferred.includes(name))).toEqual([]);
  });

  it("refuses every HTTP route outside the list", async () => {
    const t = newTestWithAccounts();
    await seedWorkspace(t);
    await t.mutation(internal.bridge.drain, {});
    await t.mutation(internal.bridge.freeze, {});
    const routes = http.getRoutes().filter(([, method]) => method !== "OPTIONS");
    expect(routes.length).toBeGreaterThan(10);
    const open: string[] = [];
    for (const [path, method] of routes) {
      const response = await t.fetch(path.replace("*", "probe"), {
        method,
        ...(method === "GET" ? {} : { body: "{}" }),
      });
      if (response.status !== 503 || !(await response.text()).includes("server_frozen")) {
        open.push(`${method} ${path}`);
      }
    }
    expect(open.sort()).toEqual(OPEN_ROUTES);
  });

  it("refuses every Better Auth endpoint outside the list", () => {
    const endpoints = Object.values(createAuth({} as never).api) as unknown as readonly {
      readonly path?: string;
      readonly options?: { readonly method?: string | readonly string[] };
    }[];
    const requests = endpoints.flatMap(({ path, options }) =>
      path === undefined ? [] : [options?.method ?? "GET"].flat().map((method) => [method, path]),
    ) as [method: string, path: string][];
    expect(requests).toContainEqual(["POST", "/sign-in/email"]);
    const open = requests
      .filter(([method, path]) =>
        authReadAllowedWhileFrozen(new Request(`${SITE}/api/auth${path}`, { method })),
      )
      .map(([method, path]) => `${method} ${path}`);
    expect([...new Set(open)].sort()).toEqual(OPEN_AUTH_ENDPOINTS);
  });

  it("runs crons only through functions the first test covers", async () => {
    const functions = await writingFunctions();
    const targets = Object.values(crons.crons).map((cron) => cron.name);
    expect(targets.length).toBeGreaterThan(10);
    expect(targets.filter((name) => !functions.has(name))).toEqual([]);
  });

  it("lets nothing else write to the Better Auth component", () => {
    const uses = sources().flatMap(([file, text]) =>
      [...text.matchAll(/\bcomponents\.\w+(?:\.\w+)*/g)].map(([use]) => `${file} ${use}`),
    );
    expect([...new Set(uses)].sort()).toEqual([
      "auth.ts components.betterAuth",
      "auth.ts components.betterAuth.adapter.findMany",
      "auth.ts components.betterAuth.adapter.findOne",
      "authWrites.ts components.betterAuth.adapter",
    ]);
  });

  it("has one component, and that component starts nothing by itself", () => {
    // A component's crons run without passing through this app's functions.
    const config = readFileSync(
      fileURLToPath(new URL("../convex/convex.config.ts", import.meta.url)),
      "utf8",
    );
    expect(config.match(/\bapp\.use\(\w+/g)).toEqual(["app.use(betterAuth"]);
    const files = Object.keys(betterAuthTest.modules);
    expect(files.length).toBeGreaterThan(0);
    expect(files.filter((file) => /crons/i.test(file))).toEqual([]);
  });
});
