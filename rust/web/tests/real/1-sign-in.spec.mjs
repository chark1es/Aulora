// From an empty server to everyone's own account. This file runs first, because
// a server is claimed only once.
import { randomBytes } from "node:crypto";
import { expect } from "@playwright/test";
import {
  CODE,
  OWNER,
  PASSWORD,
  SITE,
  authenticator,
  fresh,
  heading,
  mailed,
  stage,
  test,
  test as withPeople,
  view,
} from "./people.mjs";

const title = (page) => page.getByRole("heading", { level: 1 });
const field = (page, name) => page.getByRole("textbox", { name, exact: true });
const press = (page, name) => page.getByRole("button", { name, exact: true }).click();
const password = (page, name = "Password") => page.getByLabel(name, { exact: true });

async function start(page, path = "/") {
  await page.goto(path);
  await expect(page.locator("#starting")).toHaveCount(0, { timeout: 30_000 });
}

async function signIn(page, email, secret = PASSWORD) {
  await field(page, "Email").fill(email);
  await password(page).fill(secret);
  await press(page, "Sign in");
}

/**
 * WebKit sets an inline style inside each `<select>` that it creates, and then
 * refuses it. The policy is right, and nothing is lost by it.
 */
const REFUSED =
  "Refused to apply a stylesheet because its hash, its nonce, or 'unsafe-inline' does not appear " +
  "in the style-src directive of the Content Security Policy.";

test("a new server gets an owner and a mail relay", async ({ page, context, browserName }) => {
  const errors = [];
  let refused = 0;
  let signedIn = false;
  page.on("console", (line) => {
    // The client asks who is signed in, and browsers report the answer
    // "nobody" as an error. Only that answer, and only before the sign-in.
    const { url } = line.location();
    const nobody = !signedIn && url.endsWith("/v2/query/identity.me") && / 401 /.test(line.text());
    if (browserName === "webkit" && line.text() === REFUSED) refused++;
    else if (line.type() === "error" && !nobody) errors.push(`${line.text()} ${url}`);
  });
  page.on("pageerror", (error) => errors.push(`${error}`));
  await start(page);
  await expect(title(page)).toHaveText("Set up this server");
  await field(page, "Setup token").fill("fixture-setup-token");
  await field(page, "Name of the workspace").fill("Ridgeline");
  await field(page, "Your name").fill(OWNER.name);
  await field(page, "Your email").fill(OWNER.email);
  await password(page).fill(PASSWORD);
  signedIn = true;
  await press(page, "Set up");
  await expect(heading(page)).toHaveText("Chat");

  await expect(page.getByText(/Nobody else can join yet/)).toBeVisible();
  await page.getByRole("link", { name: "Set it up" }).click();
  await expect(heading(page)).toHaveText("Mail");
  await field(page, "Sender").fill("Ridgeline <aulora@example.test>");
  await field(page, "Host").fill("127.0.0.1");
  await field(page, "Port").fill("38025");
  await page.getByLabel("Encryption").selectOption("none");
  await press(page, "Save");
  await expect(page.getByText("Saved. Send a test now.")).toBeVisible();
  await press(page, "Send a test");
  await expect(page.getByText("The relay accepted the test. Mail works.")).toBeVisible();
  await expect(page.getByText(/Nobody else can join yet/)).toHaveCount(0);
  expect(await stage(context, "mail", { to: OWNER.email })).toHaveLength(1);

  // The owner proves their own address later, from the settings.
  await page.goto("/settings");
  await press(page, "Confirm this address");
  await field(page, "Code from the mail").fill(await mailed(context, OWNER.email, CODE));
  await press(page, "Confirm");
  await expect(page.getByRole("button", { name: "Confirm this address" })).toHaveCount(0);
  expect(errors).toEqual([]);
  if (browserName === "webkit") {
    // Two on the mail page and one in the settings. One more would be ours.
    expect(refused).toBe(3);
    // The proof: a bare one, without anything of the client.
    await page.evaluate(() => document.body.append(document.createElement("select")));
    await expect.poll(() => refused).toBe(4);
  }
});

withPeople("someone signs up, and a wrong code doesn't let them in", async ({ owner, page, context }) => {
  await owner.run("access.update_settings", { signupEnabled: true, inviteOnly: false });
  const email = fresh("nora");
  await start(page);
  await press(page, "Create an account");
  await expect(title(page)).toHaveText("Create an account");
  await expect(title(page)).toBeFocused();
  await field(page, "Name").fill("Nora Finch");
  await field(page, "Email").fill(email);
  await password(page).fill("short");
  await press(page, "Create account");
  await expect(page.getByRole("alert").filter({ hasText: "at least" })).toBeVisible();
  // What was typed is still there.
  await expect(field(page, "Email")).toHaveValue(email);
  await password(page).fill(PASSWORD);
  await press(page, "Create account");
  await expect(title(page)).toHaveText("Confirm your address");
  const code = await mailed(context, email, CODE);
  const wrong = String((Number(code) + 1) % 100_000_000).padStart(8, "0");
  await field(page, "Code from the mail").fill(wrong);
  await press(page, "Continue");
  await expect(page.getByText(/That code is wrong/)).toBeVisible();
  await field(page, "Code from the mail").fill(`${code.slice(0, 4)} ${code.slice(4)}`);
  await press(page, "Continue");
  await expect(heading(page)).toHaveText("Chat");
});

test("a field that someone is in keeps the focus when the step has just changed", async ({ page }) => {
  await start(page);
  await press(page, "Forgot your password?");
  await expect(title(page)).toHaveText("Choose a new password");
  await expect(title(page)).toBeFocused();
  // All of this before the page draws its next frame.
  const focused = await page.evaluate(async () => {
    [...document.querySelectorAll("button")].find((one) => one.textContent === "Back").click();
    for (let i = 0; i < 1000 && !document.querySelector("input[type=password]"); i++) await null;
    document.querySelector("input[type=email]").focus();
    for (let i = 0; i < 3; i++) await new Promise(requestAnimationFrame);
    return document.activeElement.type;
  });
  expect(focused).toBe("email");
  await expect(title(page)).toHaveText("Sign in to Aulora");
});

withPeople("a second factor is set up, asked for and replaced by a backup code", async ({ member, page }) => {
  const nora = await member("Nora Finch");
  await start(page);
  await signIn(page, nora.email, "not her password 1");
  await expect(page.getByRole("alert").filter({ hasText: /./ })).toBeVisible();
  await signIn(page, nora.email);
  await expect(heading(page)).toHaveText("Chat");
  await page.goto("/settings");
  await press(page, "Set it up");
  await expect(page.getByRole("img", { name: "Code for your authenticator app" })).toBeVisible();
  const secret = await view(page).locator("code").first().textContent();
  await field(page, "Code from the app").fill(authenticator(secret));
  await press(page, "Turn on");
  const codes = view(page).getByRole("list", { name: "Backup codes" }).getByRole("listitem");
  await expect(codes).toHaveCount(10);
  const backup = await codes.first().textContent();

  for (const code of [() => authenticator(secret, 1), () => backup]) {
    await press(page, "Sign out");
    await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
    await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
    await signIn(page, nora.email);
    await expect(title(page)).toHaveText("Second factor");
    await field(page, "Code").fill(code());
    await press(page, "Continue");
    await expect(heading(page)).toHaveText("Chat");
    await page.goto("/settings");
  }
  await expect(page.getByText("It's on. 9 backup codes are left.")).toBeVisible();
});

withPeople("a forgotten password is replaced through the mail", async ({ member, page, context }) => {
  const nora = await member("Nora Finch");
  await start(page);
  await press(page, "Forgot your password?");
  await field(page, "Email").fill(nora.email);
  await press(page, "Send me a link");
  await expect(title(page)).toHaveText("Check your mail");
  const link = await mailed(context, nora.email, /(https:\/\/\S+\/reset#token=\S+)/);
  const requests = [];
  page.on("request", (request) => requests.push(request.url()));
  await page.goto(link);
  await expect(title(page)).toHaveText("Choose a new password");
  // The token is gone from the address before anyone can see or copy it.
  await expect(page).toHaveURL(`${SITE}/reset`);
  await password(page, "New password").fill(`${PASSWORD}-new`);
  await press(page, "Save");
  await expect(page.getByText(/Your new password works now/)).toBeVisible({ timeout: 30_000 });
  expect(requests.filter((url) => url.includes("token="))).toEqual([]);
  await press(page, "Sign in");
  await signIn(page, nora.email, `${PASSWORD}-new`);
  await expect(heading(page)).toHaveText("Chat");
  await expect(nora.ask("identity.me")).rejects.toThrow(/401/);
});

withPeople("a provider signs someone in, and can be connected and taken away", async ({
  owner,
  member,
  page,
  context,
}) => {
  await owner.run("access.update_settings", { signupEnabled: true, inviteOnly: false });
  const visitor = { sub: fresh("sso"), email: fresh("sam"), name: "Sam Vale", email_verified: true };
  await stage(context, "person", visitor);
  await start(page);
  await press(page, "Continue with Trail SSO");
  await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
  expect(page.url()).not.toContain("code=");
  const me = await (
    await context.request.post(`${SITE}/v2/query/identity.me`, {
      data: {},
      headers: { origin: SITE },
    })
  ).json();
  expect([me.name, me.email]).toEqual(["Sam Vale", visitor.email]);

  const nora = await member("Nora Finch");
  await stage(context, "person", { ...visitor, sub: fresh("sso"), email: nora.email });
  const own = await nora.open("/settings");
  await own.getByRole("button", { name: "Connect Trail SSO" }).click();
  const told = own.getByText(/The provider is connected/);
  await expect(told).toBeVisible({ timeout: 30_000 });
  // What the client says stays until it is dismissed, and is in nobody's way.
  const rail = own.getByRole("navigation", { name: "Aulora" });
  await rail.getByRole("link", { name: "People" }).click();
  await expect(heading(own)).toHaveText("People");
  await expect(told).toBeVisible();
  await press(own, "Dismiss");
  await expect(told).toHaveCount(0);
  await own.goto("/settings");
  await own.getByRole("button", { name: "Disconnect Trail SSO" }).click();
  await expect(own.getByRole("button", { name: "Connect Trail SSO", exact: true })).toBeVisible();
});

withPeople("an invitation is still there after a provider signed someone in", async ({
  owner,
  page,
  context,
}) => {
  await owner.run("access.update_settings", { signupEnabled: true, inviteOnly: true });
  try {
    const code = randomBytes(24).toString("hex");
    await owner.run("access.create_invite", { kind: "link", code });
    const visitor = { sub: fresh("sso"), email: fresh("lena"), name: "Lena Moor", email_verified: true };
    await stage(context, "person", visitor);
    await start(page, `/invite/${code}`);
    await press(page, "Continue with Trail SSO");
    await expect(heading(page)).toHaveText("Invitation to Ridgeline", { timeout: 30_000 });
    await expect(page).toHaveURL(`${SITE}/invite/${code}`);
    await view(page).getByRole("button", { name: "Join" }).click();
    await expect(heading(page)).toHaveText("Chat");
  } finally {
    await owner.run("access.update_settings", { inviteOnly: false });
  }
});

withPeople("a way back that leads elsewhere is never taken", async ({ owner, page, context }) => {
  await owner.run("access.update_settings", { signupEnabled: true, inviteOnly: false });
  const visitor = { sub: fresh("sso"), email: fresh("lena"), name: "Lena Moor", email_verified: true };
  await stage(context, "person", visitor);
  await page.addInitScript(() => {
    // Only this page has storage of its own, and not that of the provider.
    const kept = sessionStorage.getItem("aulora.visit");
    if (!kept) return;
    const [visit] = JSON.parse(kept);
    sessionStorage.setItem("aulora.visit", JSON.stringify([visit, "https://elsewhere.example.test/chat"]));
  });
  await start(page);
  await press(page, "Continue with Trail SSO");
  await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
  expect(new URL(page.url()).origin).toBe(SITE);
});

withPeople("an address with someone else's answer signs nobody in", async ({
  owner,
  page,
  context,
}) => {
  expect(owner.user).toBeTruthy();
  const forged = new URLSearchParams({ code: "stolen", server: SITE, tx: "a".repeat(64) });
  const asked = [];
  page.on("request", (one) => one.method() === "POST" && asked.push(new URL(one.url()).pathname));
  await start(page, `/#${forged}`);
  // The last answer that the page waits for.
  await expect(page.getByRole("button", { name: "Continue with Trail SSO" })).toBeVisible();
  await expect(title(page)).toHaveText("Sign in to Aulora");
  // The code went nowhere, and there is no session.
  expect(asked.filter((path) => path !== "/v2/query/identity.me")).toEqual([]);
  expect((await context.cookies()).filter((one) => one.name.includes("aulora"))).toEqual([]);
  const me = await context.request.post(`${SITE}/v2/query/identity.me`, {
    data: {},
    headers: { origin: SITE },
  });
  expect(me.status()).toBe(401);
  await expect(page.getByText("The sign-in didn't work. Try again.")).toBeVisible();
  await expect(page).toHaveURL(`${SITE}/`);
});

withPeople("other sessions are listed and ended, and signing out leaves nothing", async ({
  member,
  page,
}) => {
  const nora = await member("Nora Finch");
  await start(page);
  await signIn(page, nora.email);
  await expect(heading(page)).toHaveText("Chat");
  await page.goto("/settings");
  await expect(view(page).getByText("This one")).toBeVisible();
  await press(page, "End all others");
  await expect(view(page).getByRole("button", { name: /^End the session of/ })).toHaveCount(0);
  await expect(nora.ask("identity.me")).rejects.toThrow(/401/);
  await press(page, "Sign out");
  await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await page.reload();
  await expect(title(page)).toHaveText("Sign in to Aulora");
});

test("everyone can read the licences, without an account", async ({ page }) => {
  await start(page);
  const opened = page.waitForEvent("popup");
  await page.getByRole("link", { name: "Licences" }).click();
  const licences = await opened;
  await expect(licences).toHaveURL(`${SITE}/licences.html`);
  await expect(title(licences)).toHaveText("Licences");
  const leptos = licences.getByRole("listitem").filter({ hasText: /^leptos \d/ });
  await expect(leptos).toContainText("MIT");
  await leptos.getByRole("link", { name: /^text \d+$/ }).click();
  await expect(licences.locator("section:target")).toBeInViewport();
  await expect(licences.locator("section:target")).toContainText("Permission is hereby granted");
  // Nothing is as wide as the longest line of a text.
  const wide = () => document.documentElement.scrollWidth - document.documentElement.clientWidth;
  expect(await licences.evaluate(wide)).toBe(0);
});
