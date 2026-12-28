// The client in the image, from an empty server to a guest's link.
import { OWNER, expect, field, heading, password, press, signIn, start, test, title, view } from "./page.mjs";

test("a new server is set up in the browser", async ({ page, complaints }) => {
  await start(page);
  await expect(page).toHaveTitle(/Aulora/);
  await expect(title(page)).toHaveText("Set up this server");
  await field(page, "Setup token").fill(process.env.SETUP_TOKEN);
  await field(page, "Name of the workspace").fill("Test team");
  await field(page, "Your name").fill(OWNER.name);
  await field(page, "Your email").fill(OWNER.email);
  await password(page).fill(OWNER.password);
  await press(page, "Set up");
  await expect(heading(page)).toHaveText("Chat");
  expect(complaints).toEqual([]);
});

test("the owner signs in, and the client's service worker takes every file", async ({ page, complaints }) => {
  await start(page);
  await expect(title(page)).toHaveText("Sign in to Aulora");
  await signIn(page);
  // It installs only if the proxy has each file that it names.
  await page.evaluate(() => navigator.serviceWorker.ready);
  await page.getByRole("navigation", { name: "Aulora" }).getByRole("link", { name: "Settings" }).click();
  await expect(field(view(page), "Name")).toBeVisible();
  expect(complaints).toEqual([]);
});

test("a guest opens a link without an account", async ({ page, context, complaints }) => {
  await start(page, "/call/guest#synthetic-invitation-0123456789");
  await expect(page).toHaveTitle("Join a call · Aulora");
  await expect(title(page)).toHaveCount(1);
  // The program has read the invitation and taken it out of the address.
  await expect(page).toHaveURL("https://team.example.com/call/guest");
  expect(await context.cookies()).toEqual([]);
  expect(complaints).toEqual([]);
});
