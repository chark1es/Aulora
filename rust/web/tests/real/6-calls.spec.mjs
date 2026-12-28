// Calls with the real server. It has no LiveKit here. With one, they are tried in
// tests/call and in the server's own tests.
import { expect, test } from "./people.mjs";

test("a server without LiveKit says that it has no calls", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const kind = { kind: "voice", name: `porch-${Date.now()}`, private: false, members: [] };
  const channel = await owner.run("access.create_channel", kind);
  const strip = (page) => page.getByRole("region", { name: "Call of this channel" });
  const more = { name: "Open the administration" };
  for (const [person, owns] of [
    [owner, 1],
    [theo, 0],
  ]) {
    const page = await person.open(`/chat/${channel}`);
    const button = strip(page).getByRole("button", { name: "Join" });
    await expect(button).toHaveAttribute("aria-disabled", "true");
    await expect(strip(page).getByRole("link", more)).toHaveCount(0);
    // Playwright waits for a button that isn't quiet. People don't: some press it, and
    // with a screen reader most use the keyboard.
    if (owns) {
      await button.focus();
      await page.keyboard.press("Enter");
    } else {
      await button.click({ force: true });
    }
    await expect(strip(page).getByRole("status")).toHaveText("Calls aren't set up on this server.");
    await expect(strip(page).getByRole("link", more)).toHaveCount(owns);
  }
  // Someone switches them off for the workspace, while Theo looks.
  await owner.run("access.update_settings", { voiceEnabled: false });
  await expect(strip(theo.page).getByRole("status")).toHaveText(
    "Calls are switched off in this workspace.",
  );
  await owner.run("access.update_settings", { voiceEnabled: true });
  await expect(strip(theo.page).getByRole("status")).toHaveText(
    "Calls aren't set up on this server.",
  );
});
