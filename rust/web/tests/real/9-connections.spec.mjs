// Accounts at other services, as far as it goes without the service itself. The test
// answers in GitHub's place, so nothing here ever leaves this machine.
import { SITE, expect, heading, test, view } from "./people.mjs";

// Otherwise the worker can make the request that the test answers.
test.use({ serviceWorkers: "block" });

const github = (page) => view(page).getByRole("region", { name: "GitHub", exact: true });

test("someone goes to GitHub, and changes their mind there", async ({ owner, member }) => {
  await owner.run("access.set_addon", { addon: "github", enabled: true });
  const theo = await member("Theo Park");
  let asked = null;
  await theo.context.route("**/v2/connections/go?*", async (route) => {
    const answer = await route.fetch({ maxRedirects: 0 });
    asked = new URL(answer.headers().location);
    const back = new URL("/oauth/github", SITE);
    back.search = new URLSearchParams({
      error: "access_denied",
      state: asked.searchParams.get("state"),
    });
    const cookie = answer.headers()["set-cookie"];
    const body = `<!doctype html><script>location.replace(${JSON.stringify(back.href)})</script>`;
    const headers = { "content-type": "text/html", "set-cookie": cookie };
    await route.fulfill({ status: 200, headers, body });
  });
  const page = await theo.open("/settings/connections");
  await expect(heading(page)).toHaveText("Connected accounts");
  await expect(github(page)).toContainText("Not connected");
  await github(page).getByRole("button", { name: "Connect: GitHub" }).click();
  await expect(view(page).getByText("You cancelled it, so nothing has changed.")).toBeVisible();
  await expect(page).toHaveURL(`${SITE}/settings/connections`);
  expect(asked.origin).toBe("https://github.com");
  expect(asked.searchParams.get("client_id")).toBe("fixture-app");
  await expect(github(page)).toContainText("Not connected");
});

test("an owner sees what the server has, and nobody else does", async ({ owner, member }) => {
  const page = await owner.open("/settings/connections");
  const own = (page) => view(page).getByRole("region", { name: "For owners: this server" });
  await expect(own(page)).toContainText("GitHub: Ready");
  await expect(own(page)).toContainText(`${SITE}/oauth/github`);
  await expect(own(page)).toContainText("Google Drive: Not set up");
  const theirs = await (await member("Nina Vale")).open("/settings/connections");
  await expect(github(theirs)).toBeVisible();
  await expect(own(theirs)).toHaveCount(0);
});
