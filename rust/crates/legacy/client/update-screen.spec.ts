// Drives the built 1.9.1 web app in Chrome, on another origin than the server as
// in the desktop app. `run.sh` copies this into that release's `apps/web/e2e`.
import { expect, type Page, test } from "@playwright/test";

const server = process.env.LEGACY_ORIGIN as string;
const tokenKey = `aulora.session.v1:${server}`;
const token = "synthetic-expired-session";

test.use({ channel: "chrome", viewport: { width: 1280, height: 800 } });

async function expectUpdateScreen(page: Page) {
  const update = page.getByTestId("client-update-required");
  await expect(update).toContainText("Update required");
  await expect(update).toContainText("v2.0.0");
  await expect(update).toContainText("v1.9.1");
}

/** Goes through the real Connect screen, which also saves the workspace. */
async function connect(page: Page) {
  await page.goto("/");
  await page.getByLabel("Server address").fill(server);
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("heading", { name: "Harbor" })).toBeVisible();
  await page.getByRole("button", { name: "Continue" }).click();
}

test("a new workspace ends on the update screen", async ({ page }) => {
  await connect(page);
  await expectUpdateScreen(page);
});

test("a saved workspace with a stale session ends there without a retry loop", async ({ page }) => {
  await connect(page);
  await expectUpdateScreen(page);
  await page.evaluate(([key, value]) => localStorage.setItem(key, value), [tokenKey, token]);

  const sent: string[] = [];
  const answers: number[] = [];
  let sockets = 0;
  page.on("request", (request) => {
    if (request.url().includes("/api/auth/")) sent.push(request.headers().authorization ?? "");
  });
  page.on("response", (response) => {
    if (response.url().includes("/api/auth/")) answers.push(response.status());
  });
  page.on("websocket", () => {
    sockets += 1;
  });

  // The app now skips Connect and uses the addresses it saved.
  await page.reload();
  await expectUpdateScreen(page);
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key), tokenKey)).toBeNull();
  expect(sent).toContain(`Bearer ${token}`);

  await page.waitForTimeout(3_000);
  const settled = [sent.length, sockets];
  expect(new Set(answers)).toEqual(new Set([401]));
  expect(sent.length).toBeLessThan(10);
  expect(sockets).toBeLessThan(5);
  await page.waitForTimeout(5_000);
  expect([sent.length, sockets]).toEqual(settled);
  await expectUpdateScreen(page);
});
