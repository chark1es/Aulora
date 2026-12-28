import { defineConfig } from "@playwright/test";

// The installed server and the client in its image. test/web.sh starts this. One worker,
// because the files build on each other.
export default defineConfig({
  testDir: ".",
  outputDir: process.env.RESULTS,
  timeout: 90_000,
  expect: { timeout: 20_000 },
  workers: 1,
  maxFailures: 1,
  forbidOnly: true,
  reporter: [["list"]],
  use: {
    browserName: "chromium",
    baseURL: "https://team.example.com/",
    viewport: { width: 1280, height: 800 },
    trace: "retain-on-failure",
  },
});
