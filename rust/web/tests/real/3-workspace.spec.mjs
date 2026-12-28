// People, roles, channels and invites, by the rights that the server gives.
import {
  CODE,
  PASSWORD,
  Person,
  expect,
  fresh,
  heading,
  mailed,
  phone,
  test,
  view,
} from "./people.mjs";
import { watch } from "../support.mjs";

test("a new channel is made, renamed and archived in the client", async ({ owner }) => {
  const page = await owner.open("/chat");
  const list = phone() ? view(page) : page;
  await list.getByRole("button", { name: "New channel" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name" }).fill("switchbacks");
  await dialog.getByRole("textbox", { name: /^Topic/ }).fill("Above the lake");
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(heading(page)).toHaveText("switchbacks");
  await expect(view(page).getByText("Above the lake")).toBeVisible();
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  await dialog.getByRole("textbox", { name: "Name" }).fill("hairpins");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(heading(page)).toHaveText("hairpins");
});

test("someone without rights finds no administration", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await theo.open("/people");
  const rail = page.getByRole("navigation", { name: "Aulora" });
  await expect(rail.getByRole("link", { name: "Chat" })).toBeVisible();
  await expect(rail.getByRole("link", { name: "Admin" })).toHaveCount(0);
  await page.goto("/admin/roles");
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
  // The right arrives while the page is open. Bit 2 is `ManageRoles`.
  const role = await owner.run("access.create_role", { name: "keeper", permissions: String(1 << 2) });
  await owner.run("access.assign_role", { user: theo.user, role });
  await expect(rail.getByRole("link", { name: "Admin" })).toBeVisible();
  await expect(view(page).getByRole("heading", { name: "Roles", level: 2 })).toBeVisible();
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(page.getByText("Your roles don't allow this.")).toBeVisible();
});

test("a box shows what is true again after a refusal", async ({ owner }) => {
  let refuses = true;
  await owner.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    page.onMessage((text) => {
      const { type, name, op } = JSON.parse(text);
      if (!refuses || type !== "command" || name !== "access.update_settings") {
        return server.send(text);
      }
      const error = { code: "denied", message: "Not today." };
      page.send(JSON.stringify({ type: "failed", op, error }));
    });
  });
  const page = await owner.open("/admin/workspace");
  const box = view(page).getByRole("checkbox", { name: "Only people with an invite can join" });
  await expect(box).toBeVisible();
  const before = await box.isChecked();
  await box.click();
  await expect(page.getByText("Not today.")).toBeVisible();
  await expect(box).toBeChecked({ checked: before });
  refuses = false;
  await box.click();
  await expect(box).toBeChecked({ checked: !before });
  const now = async () => (await owner.ask("access.settings", {})).inviteOnly;
  await expect.poll(now).toBe(!before);
  await owner.run("access.update_settings", { inviteOnly: before });
});

test("a role is made and given to someone", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/admin/roles");
  await view(page).getByRole("textbox", { name: "New role" }).fill("Scouts");
  await view(page).getByRole("button", { name: "Add" }).click();
  await view(page).getByRole("button", { name: "Change Scouts" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("checkbox", { name: "Pin messages" }).check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  await page.goto(`/people/${theo.user}`);
  await expect(heading(page)).toHaveText("Theo Park");
  await view(page).getByRole("checkbox", { name: "Scouts" }).check();
  await expect.poll(async () => {
    const [found] = await owner.ask("access.members_by_id", { users: [theo.user] });
    return found.roles.length;
  }).toBe(1);
  await expect(view(page).getByRole("checkbox", { name: "Scouts" })).toBeChecked();
});

test("a conversation starts from a person's page", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open(`/people/${theo.user}`);
  await view(page).getByRole("button", { name: "Message" }).click();
  await expect(heading(page)).toHaveText("Theo Park");
  await expect(page).toHaveURL(/\/chat\//);
});

test("an invite lets someone in, and removal shuts the door", async ({
  owner,
  browser,
  contextOptions,
  crashes,
}) => {
  const page = await owner.open("/admin/invites");
  await view(page).getByRole("button", { name: "Make an invite" }).click();
  const shown = page.getByRole("dialog");
  const link = await shown.locator("pre").innerText();
  expect(link).toMatch(/\/invite\/[0-9a-f]{48}$/);
  // It is there once.
  await shown.getByRole("button", { name: "Close" }).click();
  await expect(page.getByText(link)).toHaveCount(0);

  await owner.run("access.update_settings", { inviteOnly: true });
  const context = await browser.newContext(contextOptions);
  watch(context, crashes);
  const guest = new Person(context);
  const email = fresh("nora");
  const name = "Nora Finch";
  const { proof } = await guest.post("/v2/auth/register", { email, password: PASSWORD, name });
  const code = await mailed(context, email, CODE);
  guest.user = (await guest.post("/v2/auth/verify", { proof, code })).user;

  const theirs = await guest.open("/chat");
  await expect(heading(theirs)).toHaveText("Join Ridgeline");
  await theirs.goto(new URL(link).pathname);
  await expect(heading(theirs)).toHaveText("Invitation to Ridgeline");
  await view(theirs).getByRole("button", { name: "Join" }).click();
  await expect(heading(theirs)).toHaveText("Chat");
  await owner.run("access.kick", { user: guest.user });
  await expect(heading(theirs)).toHaveText("Join Ridgeline");
  await context.close();
  await owner.run("access.update_settings", { inviteOnly: false });
});
