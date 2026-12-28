/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout, build output or a temp fixture, joined from fixed names or this script's own arguments, never request data. */
import { afterEach, describe, expect, it } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { createStagedUpdater, run } from "./stage.mjs";

const directories = [];
const IMAGES = new Map([
  ["convex-backend", "engine:pinned"],
  ["web", "web:local"],
  ["setup", "setup:local"],
  ["smtp-gateway", "smtp:local"],
  ["bot-runner", "bot-runner:local"],
  ["transcriber", "transcriber:local"],
  ["backup", "backup:local"],
]);
afterEach(() => {
  for (const path of directories.splice(0)) rmSync(path, { recursive: true, force: true });
});
function fixture(options = {}) {
  const repoRoot = mkdtempSync(resolve(tmpdir(), "aulora-update-"));
  directories.push(repoRoot);
  const dockerDir = resolve(repoRoot, "infra/docker");
  mkdirSync(dockerDir, { recursive: true });
  writeFileSync(resolve(dockerDir, ".env"), "INSTANCE_NAME=fixture\n");
  writeFileSync(resolve(dockerDir, ".deployed-version"), "0.1.0\n");
  const calls = [];
  let imageId = "sha256:prepared";
  let failSetup = false;
  let failedPulls = options.failedPulls ?? 0;
  const plan = {
    currentVersion: "0.1.0",
    sourceVersion: "0.1.0",
    latestVersion: "0.2.0",
    deployedVersion: "0.1.0",
    updateAvailable: true,
    apply: "fast-forward",
    gitTag: "v0.2.0",
    notes: null,
    error: null,
    autoUpdate: false,
    checkedAt: new Date().toISOString(),
  };
  const execute = async (command, given, cwd, env) => {
    calls.push([command, given, cwd, env]);
    // The answer is the same with a profile.
    const args = given[1] === "--profile" ? [given[0], ...given.slice(3)] : given;
    if (command === "git") {
      const operation = args[2];
      if (operation === "describe")
        return options.releaseTag ? `v${options.sourceVersion ?? "0.2.0"}` : "";
      if (operation === "status") return options.dirty ? " M source.ts" : "";
      if (operation === "rev-parse") return args[3] === "HEAD" ? "basecommit" : "releasecommit";
      if (operation === "merge-base" && options.diverged) throw new Error("Not a fast-forward.");
      if (operation === "worktree" && args[3] === "add") {
        const stage = args[5];
        mkdirSync(resolve(stage, "infra/docker"), { recursive: true });
        mkdirSync(resolve(stage, "packages/convex/convex/lib"), { recursive: true });
        writeFileSync(
          resolve(stage, "packages/convex/convex/lib/env.ts"),
          `export const AULORA_VERSION = "${options.sourceVersion ?? "0.2.0"}";\n`,
        );
      }
    }
    // service-image.sh; compose-versions.sh runs it against real Compose.
    if (command === "bash") return `${IMAGES.get(args[1])}\n`;
    if (command === "docker") {
      if (args[1] === "version") return options.composeVersion ?? "2.24.0";
      if (args[0] === "image") return imageId;
      if (args[0] === "inspect") return options.engineChanged ? "sha256:old-engine" : imageId;
      if (args[1] === "ps" && args.includes("backup")) return options.backups ? "runner" : "";
      if (args[1] === "ps" && (args.includes("push-relay") || args.includes("coturn")))
        return options.relays ? "relay" : "";
      if (args[1] === "ps") return options.missingEngine ? "" : "engine-container";
      if (
        args.includes("--wait") &&
        options.failHealth &&
        (options.failHealth === "engine" || args.includes("web"))
      ) {
        throw new Error("Health timeout.");
      }
      // Like the real thing: the images of the service and of all it depends on.
      if (args[1] === "config" && args.includes("--images"))
        return "postgres:pinned\nengine:pinned\nmc:pinned";
      if (args[1] === "config") {
        const services = Object.fromEntries([...IMAGES].map(([name, image]) => [name, { image }]));
        return JSON.stringify({ name: "aulora", services });
      }
      if (args[1] === "pull" && args.includes("web") && failedPulls > 0) {
        failedPulls -= 1;
        throw Object.assign(new Error("Pull failed."), { code: options.pullStatus ?? 1 });
      }
      if (args[1] === "run" && failSetup)
        throw Object.assign(new Error("Setup failed."), { output: options.setupLog });
    }
    return "";
  };
  const reported = [];
  const pauses = [];
  const updater = createStagedUpdater({
    repoRoot,
    dockerDir,
    execute,
    check: async () => plan,
    report: (text) => reported.push(text),
    pause: async (ms) => {
      pauses.push(ms);
    },
  });
  return {
    updater,
    reported,
    pauses,
    dockerDir,
    calls,
    setImage: (id) => {
      imageId = id;
    },
    failSetup: () => {
      failSetup = true;
    },
  };
}
describe("staged workspace updates", () => {
  it("prepares images without touching running containers, checkout HEAD, or deployed stamp", async () => {
    const f = fixture();
    await f.updater.download();
    expect(f.updater.ready()?.plan.latestVersion).toBe("0.2.0");
    expect(
      f.calls.some(([command, args]) => command === "docker" && ["up", "run"].includes(args[1])),
    ).toBe(false);
    expect(f.calls.some(([command, args]) => command === "git" && args[2] === "merge")).toBe(false);
    expect(readFileSync(resolve(f.dockerDir, ".deployed-version"), "utf8")).toBe("0.1.0\n");
    await f.updater.restart();
    expect(
      f.calls.some(
        ([command, args]) => command === "git" && args[2] === "merge" && args[3] === "--ff-only",
      ),
    ).toBe(true);
    expect(readFileSync(resolve(f.dockerDir, ".deployed-version"), "utf8")).toBe("0.2.0\n");
    expect(f.updater.ready()).toBeNull();
    expect(
      f.calls.some(
        ([command, args]) =>
          command === "docker" && args[1] === "up" && args.includes("bot-runner"),
      ),
    ).toBe(true);
    const setupIndex = f.calls.findIndex(
      ([command, args]) => command === "docker" && args[1] === "run" && args.includes("setup"),
    );
    const webIndex = f.calls.findIndex(
      ([command, args]) => command === "docker" && args[1] === "up" && args.includes("web"),
    );
    expect(setupIndex).toBeGreaterThan(-1);
    expect(webIndex).toBeGreaterThan(setupIndex);
    const transcriberIndex = f.calls.findIndex(
      ([command, args]) => command === "docker" && args[1] === "up" && args.includes("transcriber"),
    );
    expect(transcriberIndex).toBeGreaterThan(setupIndex);
    expect(
      f.calls.some(
        ([command, args]) =>
          command === "docker" && args[1] === "build" && args.includes("transcriber"),
      ),
    ).toBe(true);
  });
  it("requires a prepared release and refuses dirty or diverged checkouts", async () => {
    await expect(fixture().updater.restart()).rejects.toThrow("Download the update");
    const dirty = fixture({ dirty: true });
    await expect(dirty.updater.download()).rejects.toThrow("uncommitted changes");
    expect(dirty.calls.some(([command]) => command === "docker")).toBe(false);
    await expect(fixture({ diverged: true }).updater.download()).rejects.toThrow("fast-forward");
    await expect(fixture({ sourceVersion: "0.3.0" }).updater.download()).rejects.toThrow(
      "does not match",
    );
  });
  it("refuses changed configuration or substituted images before installing", async () => {
    const env = fixture();
    await env.updater.download();
    writeFileSync(resolve(env.dockerDir, ".env"), "INSTANCE_NAME=changed\n");
    await expect(env.updater.restart()).rejects.toThrow("configuration changed");
    const images = fixture();
    await images.updater.download();
    images.setImage("sha256:other");
    await expect(images.updater.restart()).rejects.toThrow("images have changed");
    expect(images.calls.some(([command, args]) => command === "docker" && args[1] === "up")).toBe(
      false,
    );
  });
  it("preserves the prepared release and old stamp after failed deployment for retry", async () => {
    const f = fixture();
    await f.updater.download();
    f.failSetup();
    await expect(f.updater.restart()).rejects.toThrow("Setup failed");
    expect(f.updater.ready()).not.toBeNull();
    expect(readFileSync(resolve(f.dockerDir, ".deployed-version"), "utf8")).toBe("0.1.0\n");
    expect(
      JSON.parse(readFileSync(resolve(f.dockerDir, ".update-status.json"), "utf8")),
    ).toMatchObject({ state: "ready", error: "Setup failed." });
    expect(existsSync(resolve(f.dockerDir, ".env"))).toBe(true);
  });
  it("recreates a changed engine and waits before setup, but keeps a matching engine", async () => {
    for (const engineChanged of [false, true]) {
      const f = fixture({ engineChanged });
      await f.updater.download();
      await f.updater.restart();
      const recreated = f.calls.findIndex(
        ([, args]) => args.includes("--force-recreate") && args.includes("convex-backend"),
      );
      expect(recreated !== -1).toBe(engineChanged);
      const wait = f.calls.findIndex(([, args]) => args.includes("--wait"));
      const setup = f.calls.findIndex(([, args]) => args[1] === "run" && args.includes("setup"));
      expect(wait).toBeGreaterThan(recreated);
      expect(setup).toBeGreaterThan(wait);
      expect(f.calls.at(wait)?.[1]).toContain("120");
    }
  });
  it("retains the ready marker and stamp on engine or final web health failure", async () => {
    for (const failHealth of ["engine", "web"]) {
      const f = fixture({ engineChanged: true, failHealth });
      await f.updater.download();
      await expect(f.updater.restart()).rejects.toThrow("Health timeout");
      expect(f.updater.ready()).not.toBeNull();
      expect(readFileSync(resolve(f.dockerDir, ".deployed-version"), "utf8")).toBe("0.1.0\n");
      expect(
        JSON.parse(readFileSync(resolve(f.dockerDir, ".update-status.json"), "utf8")),
      ).toMatchObject({ state: "ready", error: "Health timeout." });
      if (failHealth === "engine") {
        expect(f.calls.some(([, args]) => args[1] === "run")).toBe(false);
      }
    }
  });
});

it("starts dependencies before setup when the engine container is absent", async () => {
  const f = fixture({ missingEngine: true });
  await f.updater.download();
  await f.updater.restart();
  const start = f.calls.findIndex(
    ([, args]) =>
      args.join(" ") === "compose up -d --no-build --wait --wait-timeout 120 convex-backend",
  );
  const setup = f.calls.findIndex(([, args]) => args[1] === "run");
  expect(start).toBeGreaterThan(-1);
  expect(setup).toBeGreaterThan(start);
  expect(
    f.calls.some(
      ([, args]) => args.includes("--force-recreate") && args.includes("convex-backend"),
    ),
  ).toBe(false);
});

it("rejects an old Compose plugin before building images", async () => {
  const f = fixture({ composeVersion: "2.23.3" });
  await expect(f.updater.download()).rejects.toThrow("Docker Compose >= 2.24 is required");
  expect(f.calls.some(([command, args]) => command === "docker" && args[1] === "build")).toBe(
    false,
  );
});

it("probes the Compose version once per updater after a passing check", async () => {
  const f = fixture();
  await f.updater.download();
  const probes = f.calls.filter(([command, args]) => command === "docker" && args[1] === "version");
  expect(probes).toHaveLength(1);
});

describe("published images", () => {
  const compose = (f, operation) =>
    f.calls.filter(([command, args]) => command === "docker" && args[1] === operation);

  it("pulls the release images for a staged release tag and never builds", async () => {
    const f = fixture({ releaseTag: true });
    await f.updater.download();
    expect(compose(f, "build")).toHaveLength(0);
    const pulls = compose(f, "pull").filter(([, args]) => args.includes("web"));
    expect(pulls).toHaveLength(1);
    expect(pulls[0][1]).toEqual([
      "compose",
      "pull",
      "web",
      "setup",
      "smtp-gateway",
      "bot-runner",
      "transcriber",
    ]);
    expect(Object.keys(pulls[0][3])).not.toContain("AULORA_IMAGE_TAG");
    expect(f.updater.ready()?.imageTag).toBeNull();
    await f.updater.restart();
    for (const [, , , env] of compose(f, "up")) expect(env).toEqual({});
  });

  it("builds locally and restarts with the local tag for a non-release commit", async () => {
    const f = fixture();
    await f.updater.download();
    expect(compose(f, "pull").some(([, args]) => args.includes("web"))).toBe(false);
    expect(compose(f, "build")[0][3]).toEqual({ AULORA_IMAGE_TAG: "local" });
    expect(f.updater.ready()?.imageTag).toBe("local");
    await f.updater.restart();
    for (const [, , , env] of compose(f, "up")) expect(env).toEqual({ AULORA_IMAGE_TAG: "local" });
  });

  it("updates the backup runner where one runs, and starts none elsewhere", async () => {
    const lines = (f) => f.calls.map(([, args]) => args.join(" "));
    const recreate = "compose --profile backups up -d --no-deps --no-build --force-recreate backup";
    const f = fixture({ releaseTag: true, backups: true });
    await f.updater.download();
    expect(lines(f)).toContain(
      "compose --profile backups pull web setup smtp-gateway bot-runner transcriber backup",
    );
    expect(f.updater.ready()?.imageIds.backup.name).toBe("backup:local");
    expect(lines(f)).not.toContain(recreate);
    await f.updater.restart();
    const stop = lines(f).indexOf("compose --profile backups stop backup");
    const setup = lines(f).indexOf("compose run --rm setup");
    expect(stop).toBeGreaterThan(-1);
    expect(setup).toBeGreaterThan(stop);
    expect(lines(f).indexOf(recreate)).toBeGreaterThan(setup);
    expect(lines(f)).not.toContain("compose --profile backups start backup");
    const other = fixture({ releaseTag: true });
    await other.updater.download();
    await other.updater.restart();
    expect(other.updater.ready()).toBeNull();
    expect(lines(other)).not.toContain(recreate);
  });

  it("updates the push relay and the call relay where they run", async () => {
    const relays = [
      "compose --profile push-relay up -d --no-deps push-relay",
      "compose --profile turn up -d --no-deps coturn",
    ];
    for (const options of [{ releaseTag: true }, {}]) {
      const f = fixture({ ...options, relays: true });
      await f.updater.download();
      await f.updater.restart();
      const lines = f.calls.map(([, args]) => args.join(" "));
      for (const line of relays) expect(lines).toContain(line);
      expect(lines.includes("compose --profile push-relay build push-relay")).toBe(
        options.releaseTag !== true,
      );
    }
    const without = fixture({ releaseTag: true });
    await without.updater.download();
    await without.updater.restart();
    const lines = without.calls.map(([, args]) => args.join(" "));
    for (const line of relays) expect(lines).not.toContain(line);
  });

  it("starts the old backup runner again when setup fails", async () => {
    const f = fixture({ releaseTag: true, backups: true });
    await f.updater.download();
    f.failSetup();
    await expect(f.updater.restart()).rejects.toThrow("Setup failed.");
    expect(f.calls.at(-1)[1].join(" ")).toBe("compose --profile backups start backup");
    expect(f.updater.ready()).not.toBeNull();
  });

  it("shows why setup failed, without secrets", async () => {
    const token = "0123456789abcdef".repeat(3);
    const f = fixture({
      releaseTag: true,
      setupLog: `[setup] ERROR: could not deploy the functions\nsetup token: ${token}\n`,
    });
    await f.updater.download();
    f.failSetup();
    await expect(f.updater.restart()).rejects.toThrow("Setup failed.");
    const shown = f.reported.join("\n");
    expect(shown).toContain("ERROR: could not deploy the functions\nsetup token: ***");
    expect(shown).not.toContain(token);
  });

  it("keeps a failed command's output out of the printed error", async () => {
    const failed = run("bash", ["-c", "echo synthetic-output; exit 3"], tmpdir());
    const error = await failed.catch((cause) => cause);
    expect(error.code).toBe(3);
    expect(error.output).toContain("synthetic-output");
    expect(Object.keys(error)).not.toContain("output");
  });

  it("updates the backup runner after a download by an older updater", async () => {
    for (const releaseTag of [true, false]) {
      const f = fixture({ releaseTag, backups: true });
      await f.updater.download();
      // Up to 1.9.1 the marker didn't name the runner's image.
      const marker = resolve(f.dockerDir, ".update-ready.json");
      const prepared = JSON.parse(readFileSync(marker, "utf8"));
      delete prepared.imageIds.backup;
      writeFileSync(marker, JSON.stringify(prepared));
      f.calls.length = 0;
      await f.updater.restart();
      const lines = f.calls.map(([, args]) => args.join(" "));
      const fetched = lines.indexOf(
        `compose --profile backups ${releaseTag ? "pull" : "build"} backup`,
      );
      expect(fetched).toBeGreaterThan(lines.indexOf("compose run --rm setup"));
      expect(lines.findIndex((line) => line.endsWith("--force-recreate backup"))).toBeGreaterThan(
        fetched,
      );
    }
  });

  it("repeats a pull that fails twice and does not build", async () => {
    const f = fixture({ releaseTag: true, failedPulls: 2 });
    await f.updater.download();
    expect(f.pauses).toEqual([5_000, 15_000]);
    expect(compose(f, "pull").filter(([, args]) => args.includes("web"))).toHaveLength(3);
    expect(compose(f, "build")).toHaveLength(0);
    expect(f.updater.ready()?.imageTag).toBeNull();
  });

  it("neither repeats nor builds after an interrupted pull", async () => {
    const f = fixture({ releaseTag: true, failedPulls: 3, pullStatus: 130 });
    await expect(f.updater.download()).rejects.toThrow("Pull failed.");
    expect(f.pauses).toEqual([]);
    expect(compose(f, "build")).toHaveLength(0);
    expect(f.updater.ready()).toBeNull();
  });

  it("falls back to a local build and says why when the pull fails three times", async () => {
    const f = fixture({ releaseTag: true, failedPulls: 3 });
    await f.updater.download();
    expect(f.reported.at(-1)).toContain("in three attempts");
    expect(f.reported.at(-1)).toContain("Building them from source now");
    expect(compose(f, "build")[0][3]).toEqual({ AULORA_IMAGE_TAG: "local" });
    expect(f.updater.ready()?.imageTag).toBe("local");
  });
});
