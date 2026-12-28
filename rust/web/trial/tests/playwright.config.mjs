import { defineConfig, devices } from "@playwright/test";

const desktop = { width: 1280, height: 800 };
export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.mjs",
  outputDir: "../../results/files",
  timeout: 90_000,
  expect: { timeout: 10_000 },
  workers: 1,
  reporter: [["list"], ["json", { outputFile: "../../results/results.json" }]],
  webServer: {
    command: "node serve.mjs",
    url: "http://127.0.0.1:38300/",
    reuseExistingServer: false,
  },
  use: { baseURL: "http://127.0.0.1:38300/" },
  projects: [
    { name: "chromium-desktop", use: { browserName: "chromium", viewport: desktop } },
    { name: "chromium-phone", use: { ...devices["Pixel 7"] } },
    { name: "firefox-desktop", use: { browserName: "firefox", viewport: desktop } },
    {
      name: "firefox-phone",
      use: {
        browserName: "firefox",
        viewport: { width: 412, height: 839 },
        hasTouch: true,
      },
    },
    { name: "webkit-desktop", use: { browserName: "webkit", viewport: desktop } },
    { name: "webkit-phone", use: { ...devices["iPhone 15"] } },
  ],
});
