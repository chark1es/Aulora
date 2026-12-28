import { defineConfig, devices } from "@playwright/test";

const desktop = { width: 1280, height: 800 };
// Software graphics, because CI machines have no GPU. GPUI needs WebGPU or
// WebGL2, so each browser gets every chance to offer one.
const chromium = {
  launchOptions: {
    args: ["--enable-unsafe-swiftshader", "--enable-unsafe-webgpu", "--ignore-gpu-blocklist"],
  },
};
const firefox = {
  launchOptions: {
    firefoxUserPrefs: { "webgl.force-enabled": true, "webgl.disabled": false },
  },
};
export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.mjs",
  outputDir: "../../results/files",
  timeout: 90_000,
  expect: { timeout: 10_000 },
  workers: 1,
  reporter: [["list"], ["json", { outputFile: process.env.RESULTS }]],
  webServer: {
    command: "node serve.mjs",
    url: "http://127.0.0.1:38300/leptos/",
    reuseExistingServer: false,
  },
  use: { baseURL: `http://127.0.0.1:38300/${process.env.RENDERER}/` },
  projects: [
    { name: "chromium-desktop", use: { ...chromium, browserName: "chromium", viewport: desktop } },
    { name: "chromium-phone", use: { ...devices["Pixel 7"], ...chromium } },
    { name: "firefox-desktop", use: { ...firefox, browserName: "firefox", viewport: desktop } },
    {
      name: "firefox-phone",
      use: {
        ...firefox,
        browserName: "firefox",
        viewport: { width: 412, height: 839 },
        hasTouch: true,
      },
    },
    { name: "webkit-desktop", use: { browserName: "webkit", viewport: desktop } },
    { name: "webkit-phone", use: { ...devices["iPhone 15"] } },
  ],
});
