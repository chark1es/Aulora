// Accounts at other services in the released client. The fake server plays a workspace,
// and the test plays the service that the browser goes to.
import { expect, start, test } from "./support.mjs";

// Otherwise the worker makes the requests that these tests answer.
test.use({ serviceWorkers: "block" });

const SITE = "https://localhost:38443";
const view = (page) => page.locator("[data-view]:not([inert])");
const heading = (page) => view(page).getByRole("heading", { level: 1 });
const button = (page, name) => view(page).getByRole("button", { name, exact: true });
const section = (page, name) => view(page).getByRole("region", { name, exact: true });

const connection = (service, state, more = {}) => {
  const there = state === "active" || state === "lost";
  return {
    service,
    state,
    id: there ? `${service}-1` : null,
    account: there ? { id: "7", name: "mira" } : null,
    access: there ? "write" : null,
    lost: null,
    connectedAt: null,
    restingUntil: null,
    ...more,
  };
};
const setup = (level, more = {}) => ({
  service: "github",
  level,
  detail: level === "ready" ? "ready" : "It isn't set up.",
  source: null,
  missing: [],
  callback: `${SITE}/oauth/github`,
  webhook: null,
  manageUrl: null,
  ...more,
});

/** A workspace of one owner, or with somebody who only takes part. */
async function opens(server, owner) {
  await server("sign-in");
  const play = (stream, snapshot) => server("play", { stream, snapshot });
  await play("user:eli", { member: true, directs: [], more: false, preferences: [] });
  await play("workspace", {
    workspace: {
      id: "w",
      name: "Ridgeline",
      description: "",
      iconSeed: "ridgeline",
      logo: null,
      owners: ["eli"],
      inviteOnly: false,
      voiceEnabled: false,
      videoEnabled: false,
      screenShareEnabled: false,
      maxCallParticipants: 10,
      addons: ["github", "calendar", "drive"],
    },
    roles: [],
    categories: [],
    access: {
      me: {
        user: "eli",
        owner,
        nickname: null,
        roles: [],
        timeoutUntil: null,
        permissions: "0",
        sections: [],
      },
      channels: [],
      more: false,
    },
  });
}

/** Everything that the page asked at these addresses, and what it gets. */
async function plays(page, routes) {
  const asked = [];
  for (const [path, answer] of Object.entries(routes)) {
    await page.route(`**/v2/connections/${path}`, async (route) => {
      const body = route.request().postDataJSON();
      asked.push({ path, body });
      const { status = 200, ...json } = answer(body);
      await route.fulfill({ status, json });
    });
  }
  return asked;
}

/** What a service puts into the address when it sends somebody back. */
const back = (result, tx) => `/#${result}&server=${encodeURIComponent(SITE)}&tx=${tx}`;

/**
 * The service, which sends whoever comes straight back with this result. With `other`, it
 * names that visit and not the one that began.
 */
async function service(page, result, other) {
  let tx = "";
  await page.route("**/v2/connections/go?*", (route) => {
    const to = JSON.stringify(back(result, other ?? tx));
    const body = `<!doctype html><script>location.replace(${to})</script>`;
    return route.fulfill({ contentType: "text/html", body });
  });
  return (body) => {
    tx = body.tx;
    return { url: `${SITE}/v2/connections/go?ticket=1` };
  };
}

const pending = (name) => ({
  id: "p1",
  service: "github",
  account: { id: "7", name },
  access: "write",
  picked: 0,
  expiresAt: Date.now() + 600_000,
});

test("an account is connected, and nothing is used before the answer", async ({ page, server }) => {
  await opens(server, false);
  const list = (output) => server("answer", { name: "connections.list", output });
  await list([connection("github", "notConnected"), connection("googleDrive", "unavailable")]);
  await server("answer", { name: "connections.activate", output: null });
  const go = await service(page, "code=abc");
  const asked = await plays(page, { start: go, collect: () => pending("mira") });

  await start(page, "/settings");
  await view(page).getByRole("link", { name: "Connected accounts" }).click();
  await expect(heading(page)).toHaveText("Connected accounts");
  await expect(section(page, "GitHub")).toContainText("Not connected");
  // What they agree to is there before they go.
  await expect(section(page, "GitHub")).toContainText("Aulora sees only the repositories");
  // Nobody can do anything about a service that isn't set up.
  await expect(section(page, "Google Drive")).toHaveCount(0);
  // Only owners see how the server is set up.
  await expect(section(page, "For owners: this server")).toHaveCount(0);

  await button(page, "Connect: GitHub").click();
  const question = view(page).getByRole("heading", { name: "Connect GitHub as mira?" });
  await expect(question).toBeFocused();
  await expect(page).toHaveURL(`${SITE}/settings/connections`);
  await expect(section(page, "GitHub")).toContainText("Not connected");
  const [begun, collected] = asked;
  expect(begun.body).toMatchObject({ service: "github", access: "write", returnTo: "web" });
  expect(collected.body.code).toBe("abc");
  // The secret stayed in this tab until the end.
  expect(JSON.stringify(begun.body)).not.toContain(collected.body.verifier);

  await list([connection("github", "active")]);
  await view(page).getByRole("button", { name: "Connect", exact: true }).click();
  await expect(section(page, "GitHub")).toContainText("Connected as mira");
  await expect(question).toHaveCount(0);

  // The same address again counts for nothing. The page only goes back to where they were.
  await page.goto(back("code=abc", begun.body.tx));
  await expect(section(page, "GitHub")).toContainText("Connected as mira");
  await expect(page).toHaveURL(`${SITE}/settings/connections`);
  await expect(question).toHaveCount(0);
  expect(asked).toHaveLength(2);
});

test("only the visit that began here can bring an account", async ({ page, server }) => {
  await opens(server, false);
  await server("answer", {
    name: "connections.list",
    output: [connection("github", "notConnected")],
  });
  const go = await service(page, "code=abc", "someone-elses-visit");
  const asked = await plays(page, { start: go, collect: () => pending("mallory") });
  await start(page, "/settings/connections");
  await button(page, "Connect: GitHub").click();
  const refused = view(page).getByRole("alert").filter({ hasText: "didn't work. Try again." });
  await expect(refused).toBeVisible();
  await expect(section(page, "GitHub")).toContainText("Not connected");
  expect(asked.map(({ path }) => path)).toEqual(["start"]);

  // That ended the visit, so its own address is too late as well.
  await page.goto(back("code=abc", asked[0].body.tx));
  await expect(section(page, "GitHub")).toContainText("Not connected");
  await expect(page).toHaveURL(`${SITE}/settings/connections`);
  await expect(view(page).getByRole("heading", { name: /^Connect GitHub as/ })).toHaveCount(0);
  expect(asked).toHaveLength(1);
});

test("it says why an account wasn't connected", async ({ page, server }) => {
  await opens(server, false);
  const output = [connection("github", "lost", { lost: "revoked" })];
  await server("answer", { name: "connections.list", output });
  await plays(page, { start: await service(page, "error=wrong_account") });
  await start(page, "/settings/connections");
  await expect(section(page, "GitHub")).toContainText("Use the same account again: mira.");
  await button(page, "Connect: GitHub").click();
  await expect(view(page).getByRole("alert").filter({ hasText: "another account" })).toBeVisible();
  await expect(button(page, "Connect: GitHub")).toBeEnabled();
});

test("whoever disconnects Drive sees first what ends", async ({ page, server }) => {
  await opens(server, false);
  const answer = (name, output) => server("answer", { name, output });
  await answer("connections.list", [connection("googleDrive", "active")]);
  const link = { link: "l1", file: "f1", unsent: true, uncertain: false, copy: false };
  await answer("files.driveAffected", [link, { ...link, link: "l2", unsent: false }]);
  await start(page, "/settings/connections");
  await button(page, "Disconnect: Google Drive").click();
  const drive = section(page, "Google Drive");
  const files = drive.getByRole("link", { name: "Your files from Google Drive" });
  await expect(files).toHaveAttribute("href", "/drive");
  await expect(drive).toContainText("2 files in Aulora will no longer be linked");
  await expect(drive).toContainText("1 file has changes that Drive may not have yet.");

  // Meanwhile there is another one, so they look again.
  const failure = { code: "conflict", message: "Other files are linked by now." };
  await server("answer", { name: "connections.disconnect", failure, once: true });
  await answer("files.driveAffected", [link]);
  await button(page, "Disconnect Google Drive now").click();
  await expect(page.getByText("Other files are linked by now.")).toBeVisible();
  await expect(drive).toContainText("1 file in Aulora will no longer be linked");

  await answer("connections.disconnect", null);
  await answer("connections.list", [connection("googleDrive", "notConnected")]);
  await button(page, "Disconnect Google Drive now").click();
  await expect(drive).toContainText("Not connected");
  await expect(files).toHaveCount(0);
});

test("an owner registers a GitHub App", async ({ page, server }) => {
  await opens(server, true);
  const answer = (name, output) => server("answer", { name, output });
  await answer("connections.list", [connection("github", "unavailable")]);
  await answer("connections.setup", [setup("off")]);
  const asked = await plays(page, { "github-app/start": await service(page, "done=github-app") });
  await start(page, "/settings/connections");
  const own = section(page, "For owners: this server");
  await own.getByRole("textbox", { name: "Organization at GitHub" }).fill("ridgeline");
  const ready = setup("ready", { source: "registered", manageUrl: "https://github.com/apps/x" });
  await answer("connections.setup", [ready]);
  await answer("connections.list", [connection("github", "notConnected")]);
  await button(page, "Register a GitHub App").click();
  await expect(page.getByText("The GitHub App is registered.")).toBeVisible();
  expect(asked[0].body).toMatchObject({ organization: "ridgeline", returnTo: "web" });
  await expect(own).toContainText("GitHub: Ready");
  await expect(button(page, "Connect: GitHub")).toBeEnabled();
  // Everyone would have to connect again, so it asks first.
  await answer("connections.removeGithubApp", null);
  await button(page, "Forget this app").click();
  await answer("connections.setup", [setup("off")]);
  await page.getByRole("dialog").getByRole("button", { name: "Forget it" }).click();
  await expect(own).toContainText("GitHub: Not set up");
});

test("the settings of a GitHub App are a link only if a browser can open them", async ({
  page,
  server,
}) => {
  await opens(server, true);
  await server("answer", { name: "connections.list", output: [connection("github", "notConnected")] });
  const link = section(page, "For owners: this server").getByRole("link", { name: /Open its settings/ });
  // Foreign letters are as good as others, and the address stays as somebody wrote it.
  for (const [manageUrl, count] of [
    ["https://bücher.example/apps/x", 1],
    ["javascript:alert(1)", 0],
    ["https://example.com:99999/apps/x", 0],
  ]) {
    const output = [setup("ready", { source: "registered", manageUrl })];
    await server("answer", { name: "connections.setup", output });
    await start(page, "/settings/connections");
    await expect(section(page, "For owners: this server")).toContainText("GitHub: Ready");
    await expect(link).toHaveCount(count);
    if (count) await expect(link).toHaveAttribute("href", manageUrl);
  }
});

test("a list that can't be read says so and can be asked for again", async ({ page, server }) => {
  await opens(server, false);
  const failure = { code: "unavailable", message: "The server is busy." };
  await server("answer", { name: "connections.list", failure });
  await start(page, "/settings/connections");
  await expect(view(page).getByText("The server is busy.")).toBeVisible();
  const output = [connection("github", "active")];
  await server("answer", { name: "connections.list", output });
  await button(page, "Try again").click();
  await expect(section(page, "GitHub")).toContainText("Connected as mira");
});
