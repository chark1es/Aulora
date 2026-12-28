// Prints interoperability vectors made by the 1.x TypeScript. CI runs this and
// compares the output with v1.json:
//
//   bun install --frozen-lockfile
//   bun rust/crates/crypto/fixtures/generate.ts
//
// Every key and text here is synthetic.
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createEkmClient, deriveLocalMasterKey, getEkmSettings } from "../../../../packages/convex/convex/lib/ekm";
import { clearKeyCache, type EncryptionContext, openBytes, openString, sealBytes, sealString } from "../../../../packages/convex/convex/lib/sse";

type Env = Record<string, string>;

// 1.x draws every IV and nonce from here. A fixed sequence makes the output
// reproducible.
let state = 7;
Object.defineProperty(globalThis.crypto, "getRandomValues", {
  configurable: true,
  value: (array: Uint8Array) => {
    for (let index = 0; index < array.length; index += 1) {
      state = (state * 73 + 41) % 256;
      array[index] = state;
    }
    return array;
  },
});

const fromConvex = createRequire(
  new URL("../../../../packages/convex/package.json", import.meta.url),
);
const { hashPassword, symmetricDecrypt, symmetricEncrypt, verifyPassword } = await import(
  fromConvex.resolve("better-auth/crypto")
);

const base64 = (bytes: Uint8Array) => Buffer.from(bytes).toString("base64");
const pattern = (length: number) =>
  Uint8Array.from({ length }, (_, index) => (index * 31 + length) % 256);

const KEY = base64(pattern(32));
const OTHER = base64(pattern(33).slice(1));
const envs: Record<string, Env> = {
  key: { AULORA_ENCRYPTION_KEY: KEY },
  // The third key as base64url without padding, inside whitespace.
  urlKey: {
    AULORA_ENCRYPTION_KEY: ` ${OTHER.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}\n`,
  },
  version2: { AULORA_ENCRYPTION_KEY: KEY, AULORA_ENCRYPTION_KEY_VERSION: "2" },
  version3: { AULORA_ENCRYPTION_KEY: OTHER, AULORA_ENCRYPTION_KEY_VERSION: "2026-12" },
  instance: { INSTANCE_SECRET: "synthetic-instance-secret-\u00e9" },
};

const roots = [];
for (const [env, values] of Object.entries(envs)) {
  const root = await deriveLocalMasterKey(values, getEkmSettings(values));
  roots.push({ env, root: Buffer.from(root).toString("hex") });
}

// 1.x caches root keys by provider, key ID and version, not by key. A server has
// one environment per process, but this script has several that share version 1.
function freshServer(env: string) {
  clearKeyCache();
  return { env: envs[env] };
}

const strings = [];
async function text(name: string, env: string, context: EncryptionContext, plaintext: string) {
  const options = freshServer(env);
  const sealed = await sealString(context, plaintext, options);
  // What 1.x reads back, which drops a leading byte order mark.
  strings.push({ name, env, context, plaintext, sealed, opened: await openString(context, sealed, options) });
}
const message = { scope: "message", recordId: "k17channel" };
for (const env of Object.keys(envs)) {
  await text(`message under ${env}`, env, message, "Ship it on Friday");
}
await text("empty", "key", message, "");
await text("unicode", "key", message, "caf\u00e9 \u{1f980} \u6f22\u5b57\u0000\n");
await text("byte order mark", "key", message, "\ufeffmarked");
await text("no record", "key", { scope: "channel.name" }, "general");
await text("workspace salt", "key", { ...message, workspaceId: "ws-1" }, "salted");
await text("file name", "key", { scope: "file.name" }, "plan.pdf");
await text("private note", "key", { scope: "userNote", recordId: "6:author:target" }, "Met in Oslo");
await text("note title", "version2", { scope: "workspaceNote.page", recordId: "note1" }, "Plan");
await text("note body", "version2", { scope: "workspaceNote.page", recordId: "note1" }, "# Plan\n\n- one");
await text("bot environment", "key", { scope: "bot.env", recordId: "bot1" }, '{"API_TOKEN":"synthetic"}');
await text("bot source", "version3", { scope: "bot.file", recordId: "bot1" }, "print('hi')\n");

const blobs = [];
async function blob(name: string, env: string, context: EncryptionContext, plaintext: Uint8Array<ArrayBuffer>) {
  const options = freshServer(env);
  const sealed = await sealBytes(context, plaintext, options);
  if (Buffer.compare(await openBytes(context, sealed, options), plaintext) !== 0) throw Error(name);
  blobs.push({ name, env, context, plaintext: base64(plaintext), sealed: base64(sealed) });
}
const file = { scope: "file.bytes", recordId: "kg2upload" };
for (const env of Object.keys(envs)) await blob(`file under ${env}`, env, file, pattern(100));
await blob("empty file", "key", file, pattern(0));
await blob("block-aligned file", "key", file, pattern(64));
await blob("thumbnail", "key", { ...file, recordId: `${file.recordId}:thumb` }, pattern(41));

// Hashes are salted from node:crypto, which can't be seeded. Keep each recorded
// hash that Better Auth still verifies.
const recorded = new URL("v1.json", import.meta.url);
const previous = existsSync(recorded) ? JSON.parse(readFileSync(recorded, "utf8")).passwords : [];
const passwords = [];
for (const password of ["correct horse battery", "o\ufb03ce caf\u0065\u0301 \uff21", " spaces "]) {
  const kept = previous?.find((entry: { password: string }) => entry.password === password)?.hash;
  const valid = kept !== undefined && (await verifyPassword({ hash: kept, password }));
  passwords.push({ password, hash: valid ? kept : await hashPassword(password) });
}

const key = "synthetic-better-auth-secret-0123456789";
const secret = "abcdefghijklmnopqrstuvwxyzABCDEF";
const codes = ["aaaaa-bbbbb", "ccccc-ddddd", "eeeee-fffff"];
const factor = {
  authSecret: key,
  secret,
  codes,
  sealedSecret: await symmetricEncrypt({ key, data: secret }),
  sealedCodes: await symmetricEncrypt({ key, data: JSON.stringify(codes) }),
};
if ((await symmetricDecrypt({ key, data: factor.sealedSecret })) !== secret) throw Error("factor");

const providers = [];
async function provider(env: Env, response: unknown) {
  const calls: { url: string; headers: unknown; body: unknown }[] = [];
  const settings = getEkmSettings(env);
  const root = await createEkmClient(settings, {
    fetch: (async (url: string, init: RequestInit) => {
      calls.push({ url: new URL(url).href, headers: init.headers, body: init.body });
      return new Response(JSON.stringify(response));
    }) as typeof fetch,
  }).unwrap?.();
  if (root === undefined) throw Error(settings.provider);
  providers.push({ env, response, request: calls[0], root: Buffer.from(root).toString("hex") });
}
const wrapped = { AULORA_KEK_WRAPPED: "vault:v1:c3ludGhldGlj" };
const vault = { ...wrapped, AULORA_EKM_PROVIDER: "vault", VAULT_TOKEN: "synthetic-token" };
await provider({ ...vault, VAULT_ADDR: "http://vault:8200/" }, { data: { plaintext: KEY } });
await provider(
  {
    ...vault,
    VAULT_ADDR: "https://vault.example.test/base//",
    VAULT_NAMESPACE: "team-a",
    VAULT_TRANSIT_MOUNT: "keys",
    AULORA_EKM_KEY_ID: "my-kek",
  },
  { data: { plaintext: OTHER } },
);
const proxy = { ...wrapped, AULORA_EKM_PROVIDER: "http", EKM_PROXY_URL: "https://ekm.example.test/" };
await provider(proxy, { key: KEY });
await provider({ ...proxy, EKM_PROXY_TOKEN: "synthetic-proxy" }, { key: KEY.replaceAll("=", "") });
await provider(
  {
    ...wrapped,
    AULORA_EKM_PROVIDER: "gcp-kms",
    EKM_PROXY_TOKEN: "synthetic-access",
    GCP_KMS_KEY_NAME:
      "https://cloudkms.googleapis.com/v1/projects/p/locations/l/keyRings/r/cryptoKeys/k",
  },
  { plaintext: KEY },
);
await provider(
  {
    ...wrapped,
    AULORA_EKM_PROVIDER: "aws-kms",
    AWS_REGION: "eu-west-1",
    AWS_KMS_KEY_ID: "arn:aws:kms:eu-west-1:000000000000:key/synthetic",
  },
  { Plaintext: KEY },
);

console.log(JSON.stringify({ envs, roots, strings, blobs, passwords, factor, providers }, null, 2));
