import { readFileSync } from "node:fs";
import { FILE, page, ok, ev, go, active, announced, settle, shot, cr } from "./harness.mjs";

/* ===== I-10 Mark unread ============================================================================ */
const LOG = ".pane:first-of-type .log";
const row = (label) => `${LOG} .message[aria-label^="${label}"]`;
const more = (label) => `${row(label)} [aria-label="More actions"]`;
const MIRA = "Mira Solen, 10:14", THEO = "Theo Park, 10:24", LINKED = "Theo Park, 10:25", OWN = "Eli Rowan, 10:26";
const DENIED = "Only messages from other people can be marked unread";

// Which row the pane's single New line sits directly above.
const newAbove = () => ev((s) => {
  const lines = document.querySelectorAll(`${s} > .new`);
  return lines.length === 1 ? lines[0].nextElementSibling.getAttribute("aria-label").split(", linked")[0] : `${lines.length} lines`;
}, LOG);
const menu = () => ev(() => {
  const m = document.getElementById("message-menu");
  const item = m.querySelector('[role="menuitem"]');
  return { open: !m.hidden, name: m.getAttribute("aria-label"), items: m.querySelectorAll('[role^="menuitem"]').length, text: item.textContent, disabled: item.getAttribute("aria-disabled"), description: item.getAttribute("aria-description") };
});
// The strip shows once its row has focus, as it does on the way there by Tab.
const openFor = async (label) => {
  await page.focus(row(label));
  await page.focus(more(label));
  await page.keyboard.press("Enter");
  await settle();
};

const readRule = readFileSync(FILE, "utf8").split("Read rule:")[1].split("Interaction spec")[0].replace(/\s+/g, " ");
ok("I-10 the Read rule names Mark unread's exception", readRule.includes("After Mark unread (I-10), the marked messages stay unread while visible, until the reader leaves the conversation and returns, presses Esc or posts, or none of the marked messages is still loaded."), readRule);

const ring = () => ev(() => {
  const item = document.querySelector("#message-menu .item"), s = getComputedStyle(item);
  return { visible: item.matches(":focus-visible"), style: s.outlineStyle, width: s.outlineWidth, offset: s.outlineOffset };
});
await go();
await page.hover(row(THEO));
await page.click(more(THEO));
await settle();
const clicked = await ring();
ok("I-4 a pointer open rings no item", clicked.visible === false, clicked);
await page.keyboard.press("ArrowDown");
const keyed = await ring();
ok("I-4 the first arrow key rings it, inside the item", keyed.visible && keyed.style === "solid" && keyed.width === "2px" && keyed.offset === "-2px", keyed);

await go();
ok("I-10 every row's More actions is a menu button", await ev(() => [...document.querySelectorAll('.message .actions [aria-label="More actions"]')].every((b) => b.getAttribute("aria-haspopup") === "menu" && b.getAttribute("aria-expanded") === "false")));
await openFor(THEO);
const opened = await menu();
ok("I-10 it opens the Message actions menu with one item, Mark unread, focused", opened.open && opened.name === "Message actions" && opened.items === 1 && opened.text === "Mark unread" && opened.disabled === null && (await active()).text === "Mark unread", opened);
ok("I-10 the open menu keeps its row's strip, right-aligned under the button and inside the window", await ev((s) => {
  const b = document.querySelector(s), m = document.getElementById("message-menu").getBoundingClientRect(), r = b.getBoundingClientRect();
  return getComputedStyle(b.closest(".actions")).visibility === "visible" && Math.abs(m.right - r.right) <= 0.5 && Math.abs(m.top - r.bottom - 4) <= 0.5 && m.bottom <= innerHeight ? true : [m.right, r.right, m.top, r.bottom];
}, more(THEO)));
await shot("01g-message-menu.png");
await page.keyboard.press("Enter");
await settle();
ok("I-10 Mark unread moves the New line directly above that row", (await newAbove()).startsWith(THEO), await newAbove());
ok("I-10 …focus returns to the button and the status region confirms it", (await active()).label === "More actions" && (await announced()) === "Marked as unread", [await active(), await announced()]);
ok("I-10 …the grouped row below the old line stays grouped, and nothing is added to the row", await ev((s) => document.querySelector(s).classList.contains("cont"), row(LINKED)));
await openFor(LINKED);
await page.keyboard.press("Enter");
await settle();
ok("I-10 marking a grouped row restarts the run there, as a head row", (await newAbove()).startsWith(LINKED) && (await ev(() => !!document.querySelector("#offline-maps h2"))), await newAbove());
await openFor("Nina Vale");
await page.keyboard.press("Enter");
await settle();
ok("I-10 marking a later row moves the line down, and the grouped row regroups", (await newAbove()) === "Nina Vale, 10:28 AM" && (await ev(() => document.getElementById("offline-maps").classList.contains("cont") && !document.querySelector("#offline-maps h2, #offline-maps > .person"))), await newAbove());

await go();
await openFor(OWN);
const own = await menu();
ok("I-10 on the reader's own row the item is disabled and says why", own.open && own.disabled === "true" && own.description === DENIED, own);
await page.keyboard.press("Enter");
await page.keyboard.press(" ");
ok("I-10 …and activating it does nothing", (await menu()).open && (await newAbove()).startsWith("Nina Vale"), await newAbove());
const ink = await ev(() => {
  const item = document.querySelector("#message-menu .item"), hex = (c) => `#${c.match(/\d+/g).slice(0, 3).map((n) => Number(n).toString(16).padStart(2, "0")).join("")}`;
  return [hex(getComputedStyle(item).color), hex(getComputedStyle(item.parentElement).backgroundColor)];
});
ok("I-10 …drawn as a disabled control, still legible on the menu surface", cr(...ink) >= 2.5, [ink, cr(...ink)]);
await page.keyboard.press("Escape");
ok("I-10 Esc closes the menu and returns to the button", !(await menu()).open && (await active()).label === "More actions");
await page.keyboard.press("ArrowDown");
ok("I-4 ↓ on More actions opens the menu on its item", (await menu()).open && (await active()).text === "Mark unread");
await page.click(more(OWN), { force: true });
ok("I-4 a click on the opener closes it", !(await menu()).open);

await go();
await page.click(`${row(MIRA)} .body p`, { modifiers: ["Alt"] });
await settle();
ok("I-10 Alt+click on a row marks it directly, with focus on the row", (await newAbove()) === "Mira Solen, 10:14 AM" && !(await menu()).open && (await active()).label.startsWith(MIRA) && (await announced()) === "Marked as unread", [await newAbove(), await active()]);
await go();
await page.click(`${row(MIRA)} .pill[aria-label^="Flame"]`, { modifiers: ["Alt"] });
await page.click(`${row(OWN)} .body p`, { modifiers: ["Alt"] });
await settle();
ok("I-10 Alt+click on a control, or on the reader's own row, marks nothing", (await newAbove()).startsWith("Nina Vale") && (await announced()) !== "Marked as unread", await newAbove());
