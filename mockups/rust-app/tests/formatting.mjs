import { active, announced, clearAnnounce, ev, go, ok, page, paletteOpen } from "./harness.mjs";

const press = (key) => page.keyboard.press(key);
const stop = () => ev(() => {
  const stops = document.querySelectorAll('.tools button[tabindex="0"]');
  return stops.length === 1 && stops[0] === document.activeElement;
});
const disabledInk = "rgb(135, 135, 145)";
await go();
ok("I-11 tab close targets are 28px in a 32px slot with a 12px glyph", await ev(() =>
  [...document.querySelectorAll(".tab .close")].filter((b) => b.offsetParent).every((b) =>
    b.offsetWidth === 28 && b.offsetHeight === 28 && getComputedStyle(b).marginRight === "4px" &&
    b.querySelector(".i").getBoundingClientRect().width === 12)));
ok("The account button names Eli’s status as Online", await ev(() =>
  document.querySelector("button.user").ariaLabel === "Eli Rowan, Online. Account and status"));
ok("Both DM directories expose presence once in each row name", await ev(() => {
  const names = ["Mira Solen, Online", "Theo Park, Online, 1 direct message", "Nina Vale, Online", "Liv Chen, Away"];
  const rows = [...document.querySelectorAll(".navrow:has(.status)")];
  return rows.length === 2 * names.length && rows.every((row, i) =>
    row.ariaLabel === names[i % names.length] && !row.hasAttribute("aria-description") && !row.hasAttribute("aria-describedby"));
}));
ok("Liv's directory rows show and name Away with the amber crescent", await ev(() =>
  [...document.querySelectorAll('.navrow[data-dest="liv"]')].every((b) =>
    b.getAttribute("aria-label") === "Liv Chen, Away" && b.querySelector(".end").textContent === "Away" &&
    getComputedStyle(b.querySelector(".status.away")).backgroundColor === "rgb(245, 197, 101)")));
ok("Disabled Forward, Send and Redo differ from enabled Back at rest", await ev((ink) =>
  ["Forward", "Send", "Redo"].every((name) => getComputedStyle(document.querySelector(`button[aria-label="${name}"]`)).color === ink) &&
  getComputedStyle(document.querySelector('button[aria-label="Back"]')).color === "rgb(176, 177, 187)", disabledInk));
ok("Disabled Redo keeps its shortcuts in Editing, like disabled Forward", await ev(() =>
  ["Forward", "Redo"].every((name) => document.querySelector(`button[aria-label="${name}"]`).hasAttribute("aria-keyshortcuts"))));
await page.focus('[aria-label="More document actions"]');
await press("Tab");
ok("Formatting starts on Undo with one stop", (await active()).label === "Undo" && await stop());
await press("ArrowRight");
ok("Right reaches disabled Redo", (await active()).label === "Redo" && await ev(() => document.activeElement.ariaDisabled === "true"));
await press("Tab");
ok("Tab leaves Redo for the paper", await ev(() => document.activeElement.matches("[data-doc]")));
await press("Shift+Tab");
ok("Editing skips Redo on re-entry", (await active()).label === "Undo");
await press("End");
ok("End reaches Editing", (await active()).text === "Editing");
await press("ArrowLeft");
await press("Tab");
await press("Shift+Tab");
ok("Editing remembers the last enabled item", (await active()).label === "Bulleted list" && await stop());

await go("", "?readonly");
const reason = "Read only. Editing isn't available for this document.";
ok("Read only replaces Editing and describes the horizontal toolbar", await ev((why) => {
  const bar = document.querySelector('[role="toolbar"][aria-orientation="horizontal"]');
  return bar.title === why && bar.getAttribute("aria-description") === why &&
    bar.querySelector('[role="status"]').textContent === "Read only" && document.querySelector("[data-doc]").ariaLabel.endsWith("read only");
}, reason));
ok("All eight formatting controls are disabled, explained and use control ink", await ev(([why, ink]) => {
  const items = [...document.querySelectorAll(".tools button")];
  return items.length === 8 && items.every((b) => b.ariaDisabled === "true" && !b.hasAttribute("aria-keyshortcuts") &&
    b.getAttribute("aria-description") === why && getComputedStyle(b).color === ink);
}, [reason, disabledInk]));
await page.focus("[data-doc]");
for (const [key, name] of [["Shift+Tab", "Undo"], ["ArrowLeft", "Bulleted list"], ["Home", "Undo"],
  ["ArrowRight", "Redo"], ["End", "Bulleted list"], ["ArrowLeft", "Insert link"]]) {
  await press(key);
  ok(`Read only ${key} reaches ${name} as the sole stop`, (await active()).label === name && await stop());
}
await clearAnnounce();
for (const key of ["Enter", "Space", "Control+Shift+l"]) await press(key);
await page.locator('.tools [data-cmd="link"]').click({ force: true });
ok("Read-only link activation stays silent", (await announced()) === "");
await press("Tab");
await press("Shift+Tab");
ok("Read-only toolbar remembers Insert link", (await active()).label === "Insert link" && await stop());

for (const target of [".tools [data-cmd=link]", "[data-doc]"]) {
  await page.focus(target);
  ok(`Read-only ${target} has selected text before Ctrl+K`, await ev(() => document.querySelector("[data-doc] .sel") !== null));
  await press("Control+k");
  ok(`I-2 Ctrl+K opens Jump from read-only ${target} with selected text`, await paletteOpen());
  await press("Escape");
}
const tasks = page.locator('[data-doc] [role="checkbox"]');
ok("Both read-only tasks are disabled and outside the Tab order", await tasks.evaluateAll((items) =>
  items.length === 2 && items.every((item) => item.ariaDisabled === "true" && item.tabIndex === -1)));
for (const [i, checked] of ["true", "false"].entries()) {
  const task = tasks.nth(i);
  await task.click({ force: true });
  ok(`Read-only task ${i + 1} ignores clicks`, await task.getAttribute("aria-checked") === checked);
  await task.dispatchEvent("keydown", { key: " " });
  ok(`Read-only task ${i + 1} ignores Space`, await task.getAttribute("aria-checked") === checked);
}
