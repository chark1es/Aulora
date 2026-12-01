/* eslint-disable security/detect-non-literal-fs-filename -- All paths are fixed
   names inside this test's mkdtemp fixture, created and removed by the test. */
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  assertFrontendBudget,
  budgetFromBytes,
  isExcludedDesktopAsset,
  prepareFrontend,
} from "./prepare-frontend.mjs";

test("excludes the duplicated legal notices", () => {
  const excluded = ["legal", "legal/LICENSE", "legal/third-party/foo"];
  for (const path of excluded) {
    expect(isExcludedDesktopAsset(path)).toBe(true);
  }
});

test("keeps the app shell, vendors, effect assets and unrelated files", () => {
  const kept = [
    "index.html",
    "theme-boot.js",
    "push-sw.js",
    "favicon.svg",
    "assets/index-Byphdv-Q.js",
    "assets/react-CHUBdPbd.js",
    "assets/workletProcessor-CHZrfIcS.js",
    // Call-effect assets must stay: the shell CSP cannot refetch them from the
    // workspace origin, so dropping them would disable background effects.
    "assets/vision_wasm_internal-BWEwtLSW.wasm",
    "assets/vision_wasm_internal-CaWMRP85.js",
    "assets/vision_bundle-BpHKGcJN.js",
    "assets/selfie_segmenter_landscape-C0qNgSaC.tflite",
    "assets/rnnoise-lVVwgm0Y.wasm",
    "assets/rnnoise_simd-BsE3sPy6.wasm",
    "assets/deepfilter-CNR9-3B-.wasm",
    "assets/hush-worklet-Mxg_-KF_.js",
  ];
  for (const path of kept) {
    expect(isExcludedDesktopAsset(path)).toBe(false);
  }
});

test("prepareFrontend copies the shell without the excluded files", () => {
  const root = mkdtempSync(join(tmpdir(), "aulora-desktop-frontend-"));
  try {
    const source = join(root, "dist");
    const target = join(root, "dist-desktop");
    mkdirSync(join(source, "assets"), { recursive: true });
    mkdirSync(join(source, "legal"), { recursive: true });
    writeFileSync(join(source, "index.html"), "shell");
    writeFileSync(join(source, "assets", "index-abc.js"), "app");
    writeFileSync(join(source, "assets", "vision_wasm_internal-abc.wasm"), "big");
    writeFileSync(join(source, "assets", "rnnoise_simd-abc.wasm"), "big");
    writeFileSync(join(source, "legal", "LICENSE"), "legal");

    prepareFrontend({ source, target });

    expect(readdirSync(target).sort()).toEqual(["assets", "index.html"]);
    expect(readdirSync(join(target, "assets")).sort()).toEqual([
      "index-abc.js",
      "rnnoise_simd-abc.wasm",
      "vision_wasm_internal-abc.wasm",
    ]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("the committed embed budget allows the measured size and fails above it", () => {
  const budget = budgetFromBytes(10 * 1024 * 1024);
  expect(budget.maxBytes).toBeGreaterThan(10 * 1024 * 1024);
  expect(budget.maxBytes).toBeLessThanOrEqual(11 * 1024 * 1024);
  expect(assertFrontendBudget({ bytes: 10 * 1024 * 1024, budget }).remaining).toBeGreaterThan(0);
  expect(() => assertFrontendBudget({ bytes: budget.maxBytes + 1, budget })).toThrow("over the");
});

test("a missing embed budget fails with the update command", () => {
  expect(() => assertFrontendBudget({ bytes: 1, budget: undefined })).toThrow("--update-budget");
});
