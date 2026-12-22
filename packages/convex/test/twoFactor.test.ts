import { base32 } from "@better-auth/utils/base32";
import { createOTP } from "@better-auth/utils/otp";
import betterAuthTest from "@convex-dev/better-auth/test";
import { symmetricEncrypt } from "better-auth/crypto";
import { afterEach, expect, it, vi } from "vitest";
import { api, components } from "../convex/_generated/api";
import legacyRows from "./fixtures/better-auth/v1.2.0/twoFactor.json";
import { newTestWithAccounts } from "./helpers";

const site = "https://chat.example.com";
const key = "synthetic-test-secret-for-two-factor-only";
const credentials = { email: "owner@example.com", password: "synthetic-test-password" };
let nextIp = 1;

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
});

function cookies(response: Response) {
  return response.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
}

async function setup() {
  vi.stubEnv("SITE_URL", site);
  vi.stubEnv("CONVEX_SITE_URL", site);
  vi.stubEnv("BETTER_AUTH_SECRET", key);
  vi.stubEnv("SETUP_TOKEN", "test-setup");
  const t = newTestWithAccounts();
  const { ownerId } = await t.action(api.setup.initialize, {
    name: "Test",
    token: "test-setup",
    ...credentials,
  });
  const ip = `192.0.2.${nextIp++}`;
  function post(path: string, body: object, cookie = "") {
    return t.fetch(`/api/auth/${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", origin: site, "x-forwarded-for": ip, cookie },
      body: JSON.stringify(body),
    });
  }
  async function challenge() {
    const response = await post("sign-in/email", credentials);
    expect(await response.json()).toMatchObject({ twoFactorRedirect: true });
    return cookies(response);
  }
  const row = () =>
    t.run((ctx) =>
      ctx.runQuery(components.betterAuth.adapter.findOne, {
        model: "twoFactor",
        where: [{ field: "userId", value: ownerId }],
      }),
    );
  return { t, ownerId, post, challenge, row };
}

async function enroll() {
  const account = await setup();
  const { post, row } = account;
  const session = cookies(await post("sign-in/email", credentials));
  const enabled = await post("two-factor/enable", { password: credentials.password }, session);
  expect(enabled.status).toBe(200);
  const { totpURI, backupCodes } = (await enabled.json()) as {
    totpURI: string;
    backupCodes: string[];
  };
  const secret = new URL(totpURI).searchParams.get("secret");
  if (!secret) throw new Error("Missing TOTP secret");
  const otp = createOTP(new TextDecoder().decode(base32.decode(secret)));
  expect(await row()).toMatchObject({ failedVerificationCount: 0, verified: false });
  const verified = await post("two-factor/verify-totp", { code: await otp.totp() }, session);
  expect(verified.status).toBe(200);
  expect(await row()).toMatchObject({ verified: true });
  return { ...account, otp, backupCodes };
}

it("includes the lockout fields in both installed Better Auth schemas", async () => {
  // The component deploys the compiled schema, while convex-test loads the source.
  const config = import.meta.resolve("@convex-dev/better-auth/convex.config");
  const deployed = await import(new URL("./schema.js", config).href);
  const schemas = { compiled: deployed.default, source: betterAuthTest.schema };
  for (const [name, schema] of Object.entries(schemas)) {
    const fields = schema.tables.twoFactor.validator.fields;
    for (const field of ["failedVerificationCount", "lockedUntil"]) {
      expect(
        fields,
        `Missing twoFactor.${field} in the ${name} schema. Check patches/@convex-dev%2Fbetter-auth@0.12.5.patch against the installed version.`,
      ).toHaveProperty(field);
    }
  }
});

it("counts failures across sign-ins, locks the account and accepts TOTP after expiry", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  const { post, row, otp, challenge } = await enroll();
  // Better Auth permits five attempts per challenge and ten per account.
  for (let batch = 0; batch < 2; batch++) {
    const cookie = await challenge();
    for (let attempt = 1; attempt <= 5; attempt++) {
      // Stay outside the separate ten-second HTTP rate limit window.
      vi.setSystemTime(Date.now() + 11_000);
      const failed = await post("two-factor/verify-totp", { code: "invalid" }, cookie);
      expect(await failed.json()).toMatchObject({ code: "INVALID_CODE" });
      expect(await row()).toMatchObject({ failedVerificationCount: batch * 5 + attempt });
    }
  }
  const expiry = Date.now() + 15 * 60_000;
  expect(await row()).toMatchObject({ lockedUntil: expiry });
  const locked = await post(
    "two-factor/verify-totp",
    { code: await otp.totp() },
    await challenge(),
  );
  expect(locked.status).toBe(429);
  expect(await locked.json()).toMatchObject({ code: "ACCOUNT_TEMPORARILY_LOCKED" });

  vi.setSystemTime(expiry + 1);
  const cookie = await challenge();
  // A success would reset the counter on its own. Check expiry independently.
  const retry = await post("two-factor/verify-totp", { code: "invalid" }, cookie);
  expect(retry.status).toBe(401);
  expect(await row()).toMatchObject({ failedVerificationCount: 1, lockedUntil: null });
  const unlocked = await post("two-factor/verify-totp", { code: await otp.totp() }, cookie);
  expect(await unlocked.json()).toMatchObject({ token: expect.any(String) });
  expect(await row()).toMatchObject({ failedVerificationCount: 0, lockedUntil: null });
});

it("consumes a backup code once and resets the failure count", async () => {
  const { post, row, challenge, backupCodes } = await enroll();
  const cookie = await challenge();
  const path = "two-factor/verify-backup-code";
  const body = { code: backupCodes[0] };
  const failed = await post(path, { code: "invalid" }, cookie);
  expect(failed.status).toBe(401);
  expect(await row()).toMatchObject({ failedVerificationCount: 1 });
  const verified = await post(path, body, cookie);
  expect(await verified.json()).toMatchObject({ token: expect.any(String) });
  expect(await row()).toMatchObject({ failedVerificationCount: 0, lockedUntil: null });
  const replay = await post(path, body, await challenge());
  expect(await replay.json()).toMatchObject({ code: "INVALID_BACKUP_CODE" });
});

async function setupLegacyRow(fields: { failedVerificationCount?: null }) {
  const { t, ownerId, row, challenge, post } = await setup();
  const [legacy] = legacyRows;
  if (!legacy) throw new Error("Missing legacy fixture");
  const secret = await symmetricEncrypt({ key, data: legacy.secret });
  const backupCodes = await symmetricEncrypt({ key, data: legacy.backupCodes });
  await t.run(async (ctx) => {
    await ctx.runMutation(components.betterAuth.adapter.updateOne, {
      input: {
        model: "user",
        where: [{ field: "_id", value: ownerId }],
        update: { twoFactorEnabled: true },
      },
    });
    await ctx.runMutation(components.betterAuth.adapter.create, {
      input: {
        model: "twoFactor",
        data: { ...legacy, ...fields, userId: ownerId, secret, backupCodes },
      },
    });
  });
  const stored = await row();
  if ("failedVerificationCount" in fields) {
    expect(stored).toHaveProperty("failedVerificationCount", null);
  } else {
    expect(stored).not.toHaveProperty("failedVerificationCount");
  }
  expect(stored).not.toHaveProperty("lockedUntil");
  return { row, post, cookie: await challenge(), otp: createOTP(legacy.secret) };
}

const legacyCounters = [
  { state: "missing", fields: {} },
  { state: "null", fields: { failedVerificationCount: null } },
];

it.each(legacyCounters)(
  "verifies a twoFactor row with a $state failure counter",
  async ({ fields }) => {
    const { row, post, cookie, otp } = await setupLegacyRow(fields);
    const verified = await post("two-factor/verify-totp", { code: await otp.totp() }, cookie);
    expect(await verified.json()).toMatchObject({ token: expect.any(String) });
    expect(await row()).toMatchObject({ failedVerificationCount: 0, lockedUntil: null });
  },
);

it.each(legacyCounters)(
  "counts and resets a TOTP failure with a $state counter",
  async ({ fields }) => {
    const { row, post, cookie, otp } = await setupLegacyRow(fields);
    const path = "two-factor/verify-totp";
    const failed = await post(path, { code: "invalid" }, cookie);
    expect(failed.status).toBe(401);
    expect(await failed.json()).toMatchObject({ code: "INVALID_CODE" });
    const afterFailure = await row();
    expect(afterFailure).toMatchObject({ failedVerificationCount: 1 });
    expect(afterFailure.lockedUntil).toBeOneOf([undefined, null]);

    const verified = await post(path, { code: await otp.totp() }, cookie);
    expect(verified.status).toBe(200);
    expect(await verified.json()).toMatchObject({ token: expect.any(String) });
    expect(await row()).toMatchObject({ failedVerificationCount: 0, lockedUntil: null });
  },
);
