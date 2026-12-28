// The real client, as it would be released. It has no features yet.
import { expect, start, test } from "./support.mjs";

test("starts, asks for a sign-in and names what is missing", async ({ page, server }) => {
  const errors = [];
  let signedIn = false;
  page.on("console", (line) => {
    // The client asks who is signed in, and browsers report the answer
    // "nobody" as an error. Only that answer, and only before the sign-in.
    const { url } = line.location();
    const nobody = !signedIn && url.endsWith("/v2/query/identity.me") && / 401 /.test(line.text());
    if (line.type() === "error" && !nobody) errors.push(`${line.text()} ${url}`);
  });
  page.on("pageerror", (error) => errors.push(`${error}`));
  await start(page);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
  await server("sign-in");
  signedIn = true;
  await page.reload();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Aulora");
  await page.goto("/chat/c1");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Not here yet");
  expect(errors).toEqual([]);
});
