import { defineConfig, devices } from "@playwright/test";

// CLIENT is the build in dist/ and the checks for it: harness, demo or web. The last
// one is the released client, for what the real server can't show in a test. Everything
// else about it runs with that server: see real/.

const desktop = { width: 1280, height: 800 };
const projects = (name, use) => [
  { name: `${name}-desktop`, use: { browserName: name, viewport: desktop, ...use } },
];
export default defineConfig({
  testDir: ".",
  testMatch: `${process.env.CLIENT}*.spec.mjs`,
  outputDir: `../results/files/${process.env.CLIENT}`,
  timeout: 60_000,
  expect: { timeout: 15_000 },
  // One fake server, whose state each test resets.
  workers: 1,
  reporter: [["list"], ["json", { outputFile: `../results/${process.env.CLIENT}.json` }]],
  webServer: {
    command: `../target/debug/aulora-web-fake ../dist/${process.env.CLIENT} ../results/cert.pem ../results/key.pem`,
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
    // Chrome itself without a window. The other two use a smaller build.
    {
      name: "chromium-full",
      grep: /@notifications/,
      use: { browserName: "chromium", channel: "chromium", viewport: desktop },
    },
    ...projects("firefox", {}),
    ...projects("webkit", {}),
    { name: "webkit-phone", use: { ...devices["iPhone 15"] } },
  ],
});
