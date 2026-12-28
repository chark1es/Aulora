/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout, build output or a temp fixture, joined from fixed names or this script's own arguments, never request data. */
import { afterEach, expect, it } from "bun:test";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { file as bunFile, write as bunWrite } from "bun";

const directories = [];
afterEach(() => {
  for (const dir of directories.splice(0)) rmSync(dir, { recursive: true, force: true });
});

const fixture = (name) => new URL(`./fixtures/${name}`, import.meta.url);

/** A scratch checkout: deploy.sh next to fake docker/bun binaries that only record calls. */
async function scratchCheckout() {
  const root = mkdtempSync(resolve(tmpdir(), "aulora-deploy-"));
  directories.push(root);
  const dockerDir = resolve(root, "infra/docker");
  // Bun.write creates missing parent directories, so no mkdir is needed.
  await bunWrite(
    resolve(root, "packages/convex/convex/lib/env.ts"),
    'export const AULORA_VERSION = "0.2.0";\n',
  );
  await bunWrite(resolve(dockerDir, ".deployed-version"), "0.1.0\n");
  await bunWrite(
    resolve(dockerDir, "deploy.sh"),
    bunFile(new URL("../deploy.sh", import.meta.url)),
  );
  await bunWrite(
    resolve(dockerDir, "helpers.sh"),
    bunFile(new URL("../helpers.sh", import.meta.url)),
  );
  await bunWrite(resolve(dockerDir, ".env"), "BACKUP_TOKEN=synthetic-short\n");
  mkdirSync(resolve(dockerDir, "update"));
  copyFileSync(
    new URL("./service-image.sh", import.meta.url),
    resolve(dockerDir, "update/service-image.sh"),
  );
  // No Docker daemon is used: the stubs record the command contract and inject failures.
  const bin = mkdtempSync(resolve(root, "bin-"));
  copyFileSync(fixture("docker-stub.sh"), resolve(bin, "docker"));
  copyFileSync(fixture("bun-stub.sh"), resolve(bin, "bun"));
  // The pause between two downloads, noted with the calls instead of waited.
  writeFileSync(resolve(bin, "sleep"), '#!/bin/sh\necho "sleep $1" >> "$CALLS"\n', { mode: 0o755 });
  return { root, dockerDir, bin };
}

async function deploy({
  changed = false,
  missing = false,
  fail = "",
  composeVersion = "",
  noEngine = false,
  noCompose = false,
  failedPulls = 0,
  pullStatus = 1,
  releaseTag = false,
  backups = false,
  relays = false,
  args = [],
} = {}) {
  const { root, dockerDir, bin } = await scratchCheckout();
  if (releaseTag) {
    // HEAD exactly at v<AULORA_VERSION> makes this a release checkout.
    const git = (...gitArgs) =>
      spawnSync("git", ["-C", root, "-c", "user.name=t", "-c", "user.email=t@t.test", ...gitArgs]);
    git("init", "-q");
    git("add", "packages");
    git("commit", "-q", "-m", "release");
    git("tag", "v0.2.0");
  }
  const callsFile = resolve(root, "calls");
  const config = resolve(root, "compose-config.json");
  const project = await bunFile(fixture("compose-config.json")).json();
  if (noEngine) delete project.services["convex-backend"].image;
  await bunWrite(config, JSON.stringify(project));
  const result = spawnSync("bash", [resolve(dockerDir, "deploy.sh"), ...args], {
    env: {
      ...process.env,
      PATH: `${bin}:${process.env.PATH}`,
      CALLS: callsFile,
      RUNNING_IMAGE: changed ? "sha256:old" : "sha256:target",
      FAIL_HEALTH: fail,
      MISSING_ENGINE: String(missing),
      NO_COMPOSE: String(noCompose),
      FAILED_PULLS: String(failedPulls),
      PULL_STATUS: String(pullStatus),
      BACKUPS: String(backups),
      RELAYS: String(relays),
      COMPOSE_CONFIG: config,
      ...(composeVersion ? { COMPOSE_VERSION: composeVersion } : {}),
    },
    encoding: "utf8",
  });
  const callsFileHandle = bunFile(callsFile);
  const calls = ((await callsFileHandle.exists()) ? await callsFileHandle.text() : "").trim();
  const tagsHandle = bunFile(`${callsFile}.tags`);
  const tags = ((await tagsHandle.exists()) ? await tagsHandle.text() : "").trim().split("\n");
  return {
    result,
    tags,
    calls: calls === "" ? [] : calls.split("\n"),
    stamp: await bunFile(resolve(dockerDir, ".deployed-version")).text(),
  };
}

it("deploy keeps matching engines and waits for a changed engine before setup", async () => {
  for (const changed of [false, true]) {
    const f = await deploy({ changed });
    expect(f.result.status).toBe(0);
    expect(f.stamp).toBe("0.2.0\n");
    expect(
      f.calls.includes("compose up -d --no-deps --no-build --force-recreate convex-backend"),
    ).toBe(changed);
    const setup = f.calls.indexOf("compose run --rm setup");
    const wait = f.calls.findIndex((call) => call.includes("--wait-timeout 120 convex-backend"));
    expect(wait).toBeGreaterThan(-1);
    expect(setup).toBeGreaterThan(wait);
    expect(f.calls).toContain("compose build web setup smtp-gateway bot-runner transcriber");
    expect(f.calls.indexOf("compose up -d --no-deps --force-recreate transcriber")).toBeGreaterThan(
      setup,
    );
    expect(f.calls.at(-1)).toContain("--wait-timeout 120 convex-backend web");
  }
});

it("deploy preserves the old stamp on engine or web health failure", async () => {
  for (const fail of ["engine", "web"]) {
    const f = await deploy({ changed: true, fail });
    expect(f.result.status).not.toBe(0);
    expect(f.stamp).toBe("0.1.0\n");
    if (fail === "engine") expect(f.calls).not.toContain("compose run --rm setup");
  }
});

it("deploy shows why the engine did not start, without secrets", async () => {
  for (const missing of [false, true]) {
    const f = await deploy({ missing, fail: "engine" });
    expect(f.result.status).toBe(1);
    expect(f.calls).toContain(
      "compose logs --no-color --tail=60 postgres-init minio-init convex-backend",
    );
    expect(f.result.stderr).toContain("Postgres at postgres:5432 did not answer");
    expect(f.result.stderr).toContain("the setting ***");
    expect(f.result.stderr).not.toContain("synthetic-short");
  }
});

it("deploy starts engine dependencies when there is no engine container", async () => {
  const f = await deploy({ missing: true });
  expect(f.result.status).toBe(0);
  expect(f.calls).toContain("compose up -d --no-build --wait --wait-timeout 120 convex-backend");
  // The first wait already gates on health; it must not be repeated for the engine alone.
  expect(f.calls.filter((call) => call.endsWith("--wait-timeout 120 convex-backend"))).toHaveLength(
    1,
  );
  expect(f.stamp).toBe("0.2.0\n");
});

it("deploy rejects an old Compose plugin before building", async () => {
  const f = await deploy({ composeVersion: "2.23.3" });
  expect(f.result.status).toBe(2);
  expect(f.result.stderr).toContain("Docker Compose >= 2.24 is required");
  expect(f.calls.some((call) => call.includes(" build "))).toBe(false);
});

it("deploy explains a missing Compose plugin instead of a raw docker error", async () => {
  const f = await deploy({ noCompose: true });
  expect(f.result.status).toBe(2);
  expect(f.result.stderr).toContain("Docker Compose >= 2.24 is required");
  expect(f.result.stderr).not.toContain("is not a docker command");
  expect(f.calls.some((call) => call.includes(" build "))).toBe(false);
});

it("never asks Compose for the images of a service, which adds its dependencies", async () => {
  for (const file of ["../deploy.sh", "stage.mjs", "rollback.mjs"]) {
    const text = await bunFile(new URL(file, import.meta.url)).text();
    expect(text).not.toMatch(/config"?,? "?--images/);
  }
});

it("deploy stops before touching the engine when Compose names no engine image", async () => {
  const f = await deploy({ noEngine: true });
  expect(f.result.status).toBe(1);
  expect(f.result.stderr).toContain("names no image for convex-backend");
  expect(f.calls.some((call) => call.startsWith("compose up"))).toBe(false);
  expect(f.stamp).toBe("0.1.0\n");
});

it("rollback still runs on an old Compose plugin", async () => {
  const f = await deploy({ composeVersion: "2.20.0", args: ["--rollback"] });
  expect(f.result.status).toBe(0);
  expect(f.result.stderr).not.toContain("Docker Compose");
});

it("keeps the previous web and stamp when setup fails after starting a missing engine", async () => {
  const f = await deploy({ missing: true, fail: "setup" });
  expect(f.result.status).not.toBe(0);
  expect(f.stamp).toBe("0.1.0\n");
  expect(f.calls).toContain("compose up -d --no-build --wait --wait-timeout 120 convex-backend");
  expect(f.calls).toContain("compose run --rm setup");
  expect(f.calls.some((call) => call.includes("up ") && call.endsWith(" web"))).toBe(false);
});

const IMAGE_SERVICES = "web setup smtp-gateway bot-runner transcriber";

it("a development checkout builds locally with the local image tag", async () => {
  const f = await deploy();
  expect(f.result.status).toBe(0);
  expect(f.calls.some((call) => call.startsWith("compose pull web"))).toBe(false);
  expect(f.tags).toContain(`compose build ${IMAGE_SERVICES} | local`);
  // Every Aulora-image call resolves the local tag, never a stale release.
  expect(
    f.tags.filter((line) => line.startsWith("compose up")).every((l) => l.endsWith("| local")),
  ).toBe(true);
});

it("a checkout at the release tag pulls the published images and does not build", async () => {
  const f = await deploy({ releaseTag: true });
  expect(f.result.status).toBe(0);
  expect(f.calls).toContain(`compose pull ${IMAGE_SERVICES}`);
  expect(f.calls.some((call) => call.includes(" build "))).toBe(false);
  expect(f.tags.every((line) => line.endsWith("| unset"))).toBe(true);
  expect(f.calls.indexOf(`compose pull ${IMAGE_SERVICES}`)).toBeLessThan(
    f.calls.indexOf("compose run --rm setup"),
  );
});

it("--build forces a local build on a release checkout", async () => {
  const f = await deploy({ releaseTag: true, args: ["--build"] });
  expect(f.result.status).toBe(0);
  expect(f.calls.some((call) => call.startsWith("compose pull web"))).toBe(false);
  expect(f.tags).toContain(`compose build ${IMAGE_SERVICES} | local`);
});

it("--pull-images pulls on a development checkout", async () => {
  const f = await deploy({ args: ["--pull-images"] });
  expect(f.result.status).toBe(0);
  expect(f.calls).toContain(`compose pull ${IMAGE_SERVICES}`);
  expect(f.calls.some((call) => call.includes(" build "))).toBe(false);
});

it("repeats a pull that fails twice and does not build", async () => {
  const f = await deploy({ releaseTag: true, failedPulls: 2 });
  expect(f.result.status).toBe(0);
  const pull = `compose pull ${IMAGE_SERVICES}`;
  const first = f.calls.indexOf(pull);
  expect(f.calls.slice(first, first + 5)).toEqual([pull, "sleep 5", pull, "sleep 15", pull]);
  expect(f.calls.some((call) => call.includes(" build "))).toBe(false);
  expect(f.result.stderr).not.toContain("from source");
  expect(f.stamp).toBe("0.2.0\n");
});

it("stops at once when the pull was interrupted", async () => {
  const f = await deploy({ releaseTag: true, failedPulls: 3, pullStatus: 130 });
  expect(f.result.status).toBe(130);
  expect(f.calls.at(-1)).toBe(`compose pull ${IMAGE_SERVICES}`);
  expect(f.stamp).toBe("0.1.0\n");
});

it("falls back to a local build and says why when the pull fails three times", async () => {
  const f = await deploy({ releaseTag: true, failedPulls: 3 });
  expect(f.result.status).toBe(0);
  expect(f.calls.filter((call) => call === `compose pull ${IMAGE_SERVICES}`)).toHaveLength(3);
  expect(f.result.stderr).toContain("could not pull the published images in three attempts");
  expect(f.result.stderr).toContain("building them from source now instead");
  expect(f.tags).toContain(`compose build ${IMAGE_SERVICES} | local`);
  expect(f.stamp).toBe("0.2.0\n");
});

const RECREATE_BACKUP = "--profile backups up -d --no-deps --force-recreate backup";

it("updates a backup runner that is running, after setup", async () => {
  const f = await deploy({ releaseTag: true, backups: true });
  expect(f.result.status).toBe(0);
  expect(f.calls).toContain(`compose pull ${IMAGE_SERVICES} backup`);
  // Its start would change a setting while setup deploys, which Convex refuses.
  const stop = f.calls.indexOf("compose --profile backups stop backup");
  const setup = f.calls.indexOf("compose run --rm setup");
  expect(stop).toBeGreaterThan(-1);
  expect(setup).toBeGreaterThan(stop);
  expect(f.calls.indexOf(`compose ${RECREATE_BACKUP}`)).toBeGreaterThan(setup);
  expect(f.calls).not.toContain("compose --profile backups start backup");
});

it("starts the old backup runner again when setup fails", async () => {
  const f = await deploy({ releaseTag: true, backups: true, fail: "setup" });
  expect(f.result.status).not.toBe(0);
  expect(f.calls.at(-1)).toBe("compose --profile backups start backup");
  expect(f.stamp).toBe("0.1.0\n");
});

it("updates the push relay and the call relay where they run", async () => {
  const push = "compose --profile push-relay up -d --no-deps push-relay";
  const call = "compose --profile turn up -d --no-deps coturn";
  const build = "compose --profile push-relay build push-relay";
  for (const releaseTag of [true, false]) {
    const f = await deploy({ releaseTag, relays: true });
    expect(f.result.status).toBe(0);
    expect(f.calls.indexOf(push)).toBeGreaterThan(f.calls.indexOf("compose run --rm setup"));
    expect(f.calls).toContain(call);
    expect(f.calls.includes(build)).toBe(!releaseTag);
  }
  const without = await deploy();
  expect(without.calls).not.toContain(push);
  expect(without.calls).not.toContain(call);
});

it("starts no backup runner unless one runs or the profile is given", async () => {
  const without = await deploy();
  expect(without.calls.some((call) => call.includes("up ") && call.endsWith("backup"))).toBe(false);
  for (const args of [["--profile", "backups"], ["--profile=backups"]]) {
    const f = await deploy({ args });
    expect(f.result.status).toBe(0);
    expect(f.calls).toContain(`compose --profile backups build ${IMAGE_SERVICES} backup`);
    expect(f.calls).toContain(`compose --profile backups ${RECREATE_BACKUP}`);
  }
});
