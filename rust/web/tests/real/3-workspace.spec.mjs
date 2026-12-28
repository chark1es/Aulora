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
  const link = await view(page).locator("code").textContent();
  expect(link).toMatch(/\/invite\/[0-9a-f]{48}$/);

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

test("the status is set beside the channels", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const theirs = await theo.open(`/people/${owner.user}`);
  const page = await owner.open("/chat");
  const list = page.getByRole("navigation", { name: "Channels" });
  await list.getByRole("button", { name: /^Mira Solen/ }).click();
  const dialog = page.getByRole("dialog", { name: "Your status" });
  await dialog.getByRole("combobox", { name: "Status" }).selectOption({ label: "Do not disturb" });
  await dialog.getByRole("textbox", { name: "Status text" }).fill("On the ridge");
  await dialog.getByRole("button", { name: "Save the status" }).click();
  const shown = "Do not disturb · On the ridge";
  await expect(view(theirs).getByText(shown)).toBeVisible();
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(list.getByRole("button", { name: `Mira Solen ${shown}` })).toBeVisible();
  await owner.run("people.set_status", { choice: "automatic" });
  await owner.run("people.set_status_text", { text: null });
});

test("a profile says when someone was last online", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  await theo.open("/chat");
  const page = await owner.open(`/people/${theo.user}`);
  await expect(view(page).getByText("Online", { exact: true })).toBeVisible();
  await expect(view(page).getByText(/^Last online /)).toHaveCount(0);
  // Others can't tell this from having left.
  await theo.run("people.set_status", { choice: "invisible" });
  await expect(view(page).getByText("Offline", { exact: true })).toBeVisible();
  await expect(view(page).getByText(/^Last online .*\d/)).toBeVisible();
});
