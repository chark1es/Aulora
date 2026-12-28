// What both files need of the client's page.
import { expect, test as base } from "@playwright/test";

export { expect };
export const OWNER = {
  name: "Mira Solen",
  email: "owner@example.com",
  password: "a long synthetic password 7391",
};
export const title = (page) => page.getByRole("heading", { level: 1 });
export const view = (page) => page.locator("[data-view]:not([inert])");
export const heading = (page) => view(page).getByRole("heading", { level: 1 });
export const field = (page, name) => page.getByRole("textbox", { name, exact: true });
export const password = (page) => page.getByLabel("Password", { exact: true });
export const press = (page, name) => page.getByRole("button", { name, exact: true }).click();

/** Opens an address, and waits until the program has replaced the page's own text. */
export async function start(page, path = "/") {
  const answer = await page.goto(path);
  // A page without a program has no such element, so it has to be in what the proxy sent.
  expect(await answer.text()).toContain('id="starting"');
  await expect(page.locator("#starting")).toHaveCount(0, { timeout: 30_000 });
}

export async function signIn(page) {
  await field(page, "Email").fill(OWNER.email);
  await password(page).fill(OWNER.password);
  await press(page, "Sign in");
  await expect(heading(page)).toHaveText("Chat");
}

export const test = base.extend({
  /** Everything that a browser complains about: a policy, a file, a crash. */
  complaints: [
    async ({ context }, use) => {
      const complaints = [];
      context.on("weberror", (error) => complaints.push(String(error.error()?.stack ?? error.error())));
      context.on("console", (line) => {
        const { url } = line.location();
        // Browsers report the answer "nobody is signed in" as an error.
        const nobody = url.endsWith("/v2/query/identity.me") && / 401 /.test(line.text());
        if (line.type() === "error" && !nobody) complaints.push(`${line.text()} ${url}`);
      });
      await use(complaints);
    },
    { auto: true },
  ],
});
