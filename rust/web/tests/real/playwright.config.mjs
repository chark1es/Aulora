import { defineConfig, devices } from "@playwright/test";

// The client as it is released, with the real server and Postgres.

const desktop = { width: 1280, height: 800 };
const site = "https://localhost:38443";
const project = process.env.PROJECT ?? "";

export default defineConfig({
  testDir: ".",
  outputDir: `../../results/files/real-${project}`,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  // One server and one workspace for all. Each file also has to work without the ones before
  // it, because CI gives WebKit half of them at a time.
  workers: 1,
  // Without an owner or a sign-in nothing else works, and each test would wait
  // its whole time to say so.
  maxFailures: 8,
  reporter: [["list"], ["json", { outputFile: `../../results/real-${project}.json` }]],
  webServer: {
    command:
      "node stage.mjs ../../dist/web ../../results/cert.pem ../../results/key.pem ../../server/aulora",
    url: `${site}/health/ready`,
    ignoreHTTPSErrors: true,
    reuseExistingServer: false,
    timeout: 90_000,
    gracefulShutdown: { signal: "SIGTERM", timeout: 5_000 },
  },
  use: { baseURL: `${site}/`, ignoreHTTPSErrors: true, trace: "retain-on-failure" },
  projects: [
    { name: "chromium-desktop", use: { browserName: "chromium", viewport: desktop } },
    { name: "chromium-phone", use: { ...devices["Pixel 7"] } },
    { name: "firefox-desktop", use: { browserName: "firefox", viewport: desktop } },
    { name: "webkit-desktop", use: { browserName: "webkit", viewport: desktop } },
    { name: "webkit-phone", use: { ...devices["iPhone 15"] } },
  ],
});
