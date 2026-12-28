import { defineConfig, devices } from "@playwright/test";

const desktop = { width: 1280, height: 800 };
const projects = (name, use) => [
  { name: `${name}-desktop`, use: { browserName: name, viewport: desktop, ...use } },
];
export default defineConfig({
  testDir: ".",
  testMatch: "*.spec.mjs",
  outputDir: "../results/files",
  timeout: 60_000,
  expect: { timeout: 15_000 },
  // One fake server, whose state each test resets.
  workers: 1,
  reporter: [["list"], ["json", { outputFile: process.env.RESULTS ?? "../results/results.json" }]],
  webServer: {
    command: `../target/debug/aulora-web-fake ../dist ../results/cert.pem ../results/key.pem`,
    url: "http://localhost:38300/test-ready",
    ignoreHTTPSErrors: true,
    reuseExistingServer: false,
  },
  use: {
    baseURL: "https://localhost:38443/",
    ignoreHTTPSErrors: true,
    trace: "retain-on-failure",
  },
  projects: [
    ...projects("chromium", {}),
    { name: "chromium-phone", use: { ...devices["Pixel 7"] } },
    ...projects("firefox", {}),
    ...projects("webkit", {}),
    { name: "webkit-phone", use: { ...devices["iPhone 15"] } },
  ],
});
