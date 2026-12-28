// Prepare images in a separate checkout. Running containers change only on restart.
//
// A staged release tag pulls its published ghcr.io images; any other commit (or
// a pull that failed three times) builds locally tagged `local`. The choice is recorded in the
// ready marker (`imageTag`) so the later restart resolves the same image names.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { isReleaseTag, readDeclaredVersion } from "../../../packages/core/src/updates.ts";
import { checkWorkspace } from "./cli.mjs";
import { maskSecrets } from "./mask.mjs";
import { pinCurrentWebImage } from "./rollback.mjs";
import { serviceImage } from "./service-image.mjs";

export function run(command, args, cwd, env = {}) {
  return new Promise((resolveResult, reject) => {
    const child = spawn(command, args, {
      cwd,
      env: { ...process.env, GIT_TERMINAL_PROMPT: "0", ...env },
      stdio: ["ignore", "pipe", "inherit"],
    });
    let output = "";
    child.stdout.on("data", (chunk) => {
      output += chunk;
    });
    child.on("error", reject);
    child.on("close", (code) => {
      if (code === 0) {
        resolveResult(output.trim());
        return;
      }
      const error = new Error(`${command} failed (${code}). Check the host updater logs.`);
      // Not enumerable, so printing the error doesn't print a command's output:
      // some commands print a key.
      Object.defineProperties(error, { code: { value: code }, output: { value: output } });
      reject(error);
    });
  });
}
const defaultDockerDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export function createStagedUpdater({
  dockerDir = defaultDockerDir,
  repoRoot = resolve(dockerDir, "../.."),
  execute = run,
  check = checkWorkspace,
  report = (text) => process.stderr.write(`${text}\n`),
  pause = delay,
} = {}) {
  const stage = resolve(dockerDir, ".update-stage");
  const readyFile = resolve(dockerDir, ".update-ready.json");
  const statusFile = resolve(dockerDir, ".update-status.json");
  const envFile = resolve(dockerDir, ".env");
  const stamp = resolve(dockerDir, ".deployed-version");
  const git = (...args) => execute("git", ["-C", repoRoot, ...args], repoRoot);
  let composeChecked = false;
  // Environment that selects the prepared images; empty means the release default.
  let imageEnv = {};
  const compose = async (cwd, ...args) => {
    if (!composeChecked) {
      const version = await execute("docker", ["compose", "version", "--short"], cwd);
      const match = /^v?(\d+)\.(\d+)/.exec(version);
      if (!match || Number(match[1]) < 2 || (Number(match[1]) === 2 && Number(match[2]) < 24))
        throw new Error(
          `Docker Compose >= 2.24 is required (found ${version}). Upgrade the Compose plugin.`,
        );
      composeChecked = true; // Only a passing probe is cached; failures re-probe.
    }
    return execute("docker", ["compose", ...args], cwd, imageEnv);
  };
  const buildable = ["web", "setup", "smtp-gateway", "bot-runner", "transcriber"];
  const recreate = (service, profile = []) =>
    compose(
      dockerDir,
      ...profile,
      "up",
      "-d",
      "--no-deps",
      "--no-build",
      "--force-recreate",
      service,
    );
  // The backup runner is optional: update it only where it runs. This also lists
  // one that keeps restarting, but not one that the operator stopped.
  const backups = ["--profile", "backups"];
  const runsBackups = async () =>
    (await compose(dockerDir, ...backups, "ps", "-q", "backup")).trim() !== "";
  // Other optional services, only where they run. Compose recreates one if this
  // release changed its image or settings, and pulls what is missing.
  async function updateOptional(profile, service, build) {
    const optional = ["--profile", profile];
    if ((await compose(dockerDir, ...optional, "ps", "-q", service)).trim() === "") return;
    if (build) await compose(dockerDir, ...optional, "build", service);
    await compose(dockerDir, ...optional, "up", "-d", "--no-deps", service);
  }
  // Like try_download in ../helpers.sh. Ctrl+C ends this program by itself; 130
  // is what Compose returns if only Compose was interrupted.
  async function tryDownload(cwd, ...args) {
    for (const seconds of [5, 15]) {
      try {
        return await compose(cwd, ...args);
      } catch (cause) {
        if (cause?.code === 130) throw cause;
        report(`The download failed. Trying again in ${seconds} seconds.`);
        await pause(seconds * 1000);
      }
    }
    return compose(cwd, ...args);
  }
  // `run` keeps what a command prints, and setup prints there why it failed.
  async function runSetup() {
    try {
      await compose(dockerDir, "run", "--rm", "setup");
    } catch (cause) {
      if (cause?.output) {
        const tail = cause.output.trim().split("\n").slice(-60).join("\n");
        // eslint-disable-next-line security/detect-non-literal-fs-filename -- The server's own .env, next to its Compose file.
        const env = readFileSync(envFile, "utf8");
        report(`The end of setup's log, without secrets:\n${maskSecrets(tail, env)}`);
      }
      throw cause;
    }
  }
  const fingerprint = () => createHash("sha256").update(readFileSync(envFile)).digest("hex");
  const read = (path) => JSON.parse(readFileSync(path, "utf8"));
  const write = (path, value) =>
    writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600 });
  async function inspectImages(images, services) {
    const entries = [];
    for (const service of [...services, "convex-backend"]) {
      const serviceConfig = Object.getOwnPropertyDescriptor(images.services, service)?.value;
      const name = serviceConfig?.image ?? `${images.name}-${service}`;
      const id = await execute(
        "docker",
        ["image", "inspect", "--format", "{{.Id}}", name],
        dockerDir,
      );
      entries.push([service, { name, id }]);
    }
    return Object.fromEntries(entries);
  }
  async function assertPreparedImages(prepared) {
    for (const image of Object.values(prepared.imageIds)) {
      const id = await execute(
        "docker",
        ["image", "inspect", "--format", "{{.Id}}", image.name],
        dockerDir,
      );
      if (id !== image.id)
        throw new Error(
          "Prepared images have changed. Remove .update-ready.json and download the update again.",
        );
    }
  }
  async function assertClean() {
    if ((await git("status", "--porcelain")) !== "")
      throw new Error(
        "Working tree has uncommitted changes. Commit or stash them before updating.",
      );
  }
  function status(plan, state, error = null) {
    write(statusFile, { ...plan, state, error });
  }
  function ready() {
    if (!existsSync(readyFile)) return null;
    const prepared = read(readyFile);
    imageEnv = prepared.imageTag ? { AULORA_IMAGE_TAG: prepared.imageTag } : {};
    // A marker survives watcher restarts. Missing images are caught by compose
    // up --no-build on installation, without silently rebuilding the release.
    return prepared;
  }
  async function download() {
    await assertClean();
    if (!existsSync(envFile))
      throw new Error("Configure infra/docker/.env before preparing an update.");
    const plan = await check();
    if (plan.error) throw new Error(plan.error);
    if (!plan.updateAvailable) throw new Error("This workspace is already up to date.");
    const existing = ready();
    if (existing) {
      if (existing.plan.latestVersion === plan.latestVersion) return existing;
      throw new Error("Install the prepared update before downloading another release.");
    }
    status(plan, "downloading");
    let preparedCheckout = false;
    imageEnv = {};
    try {
      const baseCommit = await git("rev-parse", "HEAD");
      let commit = baseCommit;
      if (plan.apply === "fast-forward") {
        if (!isReleaseTag(plan.gitTag)) throw new Error("The published release tag is invalid.");
        await git("fetch", "origin", `refs/tags/${plan.gitTag}:refs/tags/${plan.gitTag}`);
        commit = await git("rev-parse", "--verify", `${plan.gitTag}^{commit}`);
        await git("merge-base", "--is-ancestor", baseCommit, commit);
      }
      // Remove an incomplete preparation from a previous attempt.
      if (existsSync(stage)) await git("worktree", "remove", "--force", stage);
      await git("worktree", "add", "--detach", stage, commit);
      preparedCheckout = true;
      const stagedVersion = readDeclaredVersion(
        readFileSync(resolve(stage, "packages/convex/convex/lib/env.ts"), "utf8"),
      );
      const version = plan.apply === "redeploy" ? plan.sourceVersion : plan.latestVersion;
      if (stagedVersion !== version)
        throw new Error("Release source version does not match the published version.");
      const envHash = fingerprint();
      const stageDocker = resolve(stage, "infra/docker");
      writeFileSync(resolve(stageDocker, ".env"), readFileSync(envFile), { mode: 0o600 });
      // A local build reuses the `local` image tags, so capture the currently
      // serving web image before it is overwritten. Best effort: a first
      // install has no previous image.
      await pinCurrentWebImage({ dockerDir, execute }).catch(() => null);
      // Pull the published images only for a checkout of the release tag itself.
      let pulled = false;
      const services = (await runsBackups()) ? [...buildable, "backup"] : buildable;
      const profile = services.includes("backup") ? backups : [];
      const tag = await execute(
        "git",
        ["-C", stage, "describe", "--tags", "--exact-match", "--match", `v${version}`, "HEAD"],
        stage,
      ).catch(() => "");
      if (tag === `v${version}`) {
        imageEnv = {};
        pulled = await tryDownload(stageDocker, ...profile, "pull", ...services).then(
          () => true,
          (cause) => {
            if (cause?.code === 130) throw cause;
            report(
              "Could not pull the published images in three attempts; see Docker's message above.\n" +
                "Building them from source now instead. This takes much longer and needs more memory.",
            );
            return false;
          },
        );
      }
      if (!pulled) {
        imageEnv = { AULORA_IMAGE_TAG: "local" };
        await compose(stageDocker, ...profile, "build", ...services);
      }
      await tryDownload(stageDocker, "pull", "convex-backend");
      const images = JSON.parse(
        await compose(stageDocker, ...profile, "config", "--format", "json"),
      );
      // Record immutable image IDs so a later rebuild cannot substitute another release.
      const imageIds = await inspectImages(images, services);
      const prepared = {
        plan,
        baseCommit,
        commit,
        envHash,
        imageIds,
        imageTag: imageEnv.AULORA_IMAGE_TAG ?? null,
      };
      write(readyFile, prepared);
      status(plan, "ready");
      return prepared;
    } catch (cause) {
      status(plan, "failed", cause instanceof Error ? cause.message : "Download failed.");
      if (preparedCheckout)
        await git("worktree", "remove", "--force", stage).catch(() => undefined);
      throw cause;
    }
  }
  async function restart() {
    const prepared = ready();
    if (!prepared) throw new Error("Download the update before restarting.");
    await assertClean();
    if (fingerprint() !== prepared.envHash)
      throw new Error(
        "Server configuration changed after download. Remove .update-ready.json and download the update again.",
      );
    const head = await git("rev-parse", "HEAD");
    if (head !== prepared.baseCommit && head !== prepared.commit)
      throw new Error("The checkout changed after download. Download the update again.");
    await assertPreparedImages(prepared);
    status(prepared.plan, "applying");
    let stoppedBackups = false;
    try {
      if (head !== prepared.commit) await git("merge", "--ff-only", prepared.commit);
      // Compare immutable IDs, not tags: pulling/building never updates a container.
      const target = await serviceImage({
        service: "convex-backend",
        dockerDir,
        execute,
        env: imageEnv,
      });
      const targetId = await execute(
        "docker",
        ["image", "inspect", "--format", "{{.Id}}", target],
        dockerDir,
      );
      const container = await compose(dockerDir, "ps", "-a", "-q", "convex-backend");
      const runningId = container
        ? await execute("docker", ["inspect", "--format", "{{.Image}}", container], dockerDir)
        : null;
      if (!container) {
        await compose(
          dockerDir,
          "up",
          "-d",
          "--no-build",
          "--wait",
          "--wait-timeout",
          "120",
          "convex-backend",
        );
      } else {
        if (runningId !== targetId) await recreate("convex-backend");
        await compose(
          dockerDir,
          "up",
          "-d",
          "--no-deps",
          "--no-build",
          "--no-recreate",
          "--wait",
          "--wait-timeout",
          "120",
          "convex-backend",
        );
      }
      // Backend first: a failed setup must leave the previous frontend serving,
      // and the new functions must accept that old bundle during the window.
      // A starting backup runner saves its token in Convex, which then refuses to
      // deploy. The one of releases 1.1.0 to 1.9.1 starts again and again.
      stoppedBackups = await runsBackups();
      if (stoppedBackups) await compose(dockerDir, ...backups, "stop", "backup");
      await runSetup();
      await recreate("web");
      await recreate("smtp-gateway");
      // The runner starts with the stack. Recreate it so it picks up a token
      // that `setup` just generated, and so existing installs get it at all.
      await recreate("bot-runner");
      // Always start the transcription service with the current shared token.
      // The service only restores cached models; downloads need an owner request.
      await recreate("transcriber");
      if (stoppedBackups) {
        // The updater of release 1.9.1 or older prepared no image for the runner.
        if (!prepared.imageIds.backup)
          await (prepared.imageTag
            ? compose(dockerDir, ...backups, "build", "backup")
            : tryDownload(dockerDir, ...backups, "pull", "backup"));
        await recreate("backup", backups);
        stoppedBackups = false;
      }
      await updateOptional("push-relay", "push-relay", prepared.imageTag !== null);
      await updateOptional("turn", "coturn", false);
      // Both services have healthchecks. Failure retains the ready marker and old stamp.
      await compose(
        dockerDir,
        "up",
        "-d",
        "--no-deps",
        "--no-build",
        "--no-recreate",
        "--wait",
        "--wait-timeout",
        "120",
        "convex-backend",
        "web",
      );
      const version =
        prepared.plan.apply === "redeploy"
          ? prepared.plan.sourceVersion
          : prepared.plan.latestVersion;
      writeFileSync(stamp, `${version}\n`);
      rmSync(readyFile);
      await git("worktree", "remove", "--force", stage).catch(() => undefined);
      const plan = appliedPlan(prepared.plan, version);
      status(plan, "current");
      return plan;
    } catch (cause) {
      // The old runner has to come back if the new one didn't start.
      if (stoppedBackups)
        await compose(dockerDir, ...backups, "start", "backup").catch(() => undefined);
      // Keep the marker and old stamp so the owner can retry installation.
      status(prepared.plan, "ready", cause instanceof Error ? cause.message : "Restart failed.");
      throw cause;
    }
  }
  return { download, restart, ready };
}

function appliedPlan(preparedPlan, version) {
  return {
    ...preparedPlan,
    currentVersion: version,
    sourceVersion: version,
    deployedVersion: version,
    updateAvailable: false,
    apply: "none",
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const updater = createStagedUpdater();
  const operation = process.argv[2];
  if (operation !== "download" && operation !== "restart")
    throw new Error("usage: stage.mjs download|restart");
  const action = operation === "download" ? updater.download : updater.restart;
  action().catch((cause) => {
    process.stderr.write(`${cause.message}\n`);
    process.exitCode = 1;
  });
}
