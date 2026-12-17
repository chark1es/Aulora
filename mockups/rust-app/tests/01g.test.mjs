// Aulora Rust GUI: acceptance checks for the 01g reference mockup (mockups/rust-app/01g-ember-loam.html).
// The 01e and 01f suites, updated where 01g changes a rule, plus the 01g council decisions and findings.
// Each check name starts with the I-rule group or the council item it covers. Run it as tests/README.md says;
// the Rust team can point the same assertions at the app through its accessibility tree.
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
const here = dirname(fileURLToPath(import.meta.url));
const FILE = resolve(process.argv[2] || join(here, "..", "01g-ember-loam.html"));
const F = pathToFileURL(FILE).href;
const { chromium } = await import(process.env.PLAYWRIGHT_CORE || "playwright-core");
const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
const SHOT_DIR = process.env.SHOT_DIR || "";
// WCAG 2.x contrast ratio of two #rrggbb colours.
const lum = (h) => {
  const [r, g, b] = h.replace("#", "").match(/../g).slice(0, 3).map((x) => parseInt(x, 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const cr = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return +((x + 0.05) / (y + 0.05)).toFixed(2); };
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
const errs = [];
// Every navigation gets a fresh page, so no pointer position (and no hover it implies) carries over from
// the previous section. A reused page keeps its last mouse position, and on some Chromium builds the next
// document receives a pointermove there, which clears the default state's .hovered stand-in.
let page;
const freshPage = async () => {
  if (page) await page.close();
  page = await ctx.newPage();
  page.on("pageerror", (e) => errs.push(e.message));
};
let pass = 0, fail = 0;
const ok = (name, v, detail) => {
  const good = v === true;
  good ? pass++ : fail++;
  const suffix = good ? "" : ` -> ${JSON.stringify(detail === undefined ? v : detail)}`;
  console.log(`${good ? "PASS" : "FAIL"} ${name}${suffix}`);
};
const ev = (f, a) => page.evaluate(f, a);
const go = async (hash = "", q = "", { keepStorage = false } = {}) => {
  if (!keepStorage) {
    await freshPage();
    await page.goto(F + q + hash);
    await ev(() => localStorage.clear());
  }
  await freshPage();
  await page.goto(F + q + hash);
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(250);
};
const active = () => ev(() => {
  const a = document.activeElement;
  return { tag: a.tagName, id: a.id, cls: a.className && a.className.baseVal === undefined ? a.className : "", text: (a.textContent || "").trim().slice(0, 40), visible: a.offsetParent !== null, body: a === document.body, label: a.getAttribute("aria-label") };
});
const ACCENT = "rgb(255, 155, 104)";
const center = (sel) => ev((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }, sel);
const curDest = (sel = ".pane:first-of-type") => ev((s) => document.querySelector(`${s} .tab.current`)?.dataset.dest, sel);
const tabCount = (sel) => ev((s) => document.querySelectorAll(`${s} .tab`).length, sel);
const announced = () => ev(() => document.getElementById("announce").textContent);
const paletteOpen = () => ev(() => !document.getElementById("palette-scrim").hidden);
const settle = () => page.waitForTimeout(120);
const shot = async (name) => SHOT_DIR && page.screenshot({ path: join(SHOT_DIR, name) });

/* ===== Fixtures ===================================================================================== */
const LONG = "Before we commit to offline maps on the July field trip, can we confirm the tile pack fits on the guides' oldest phones, works without a signal at the trailhead, and survives a cold restart halfway up the ridge";
const LONG_NAME = "Maximiliana Oyelaran-Vanderbijl de la Cruz Hernández (Field Ops)";
const fx = {
  longLines: () => ev(([long, name]) => {
    document.querySelectorAll(".message .body > p:first-of-type").forEach((p) => { p.textContent = long; });
    document.querySelectorAll(".message h2").forEach((h) => { h.textContent = name; });
  }, [LONG, LONG_NAME]),
  narrow: (px) => ev((w) => { document.querySelector("main").style.setProperty("--side-width", `${w}px`); }, px),
  tallLog: (sel = ".pane:first-of-type .log") => ev((s) => {
    const log = document.querySelector(s);
    for (const where of ["afterbegin", "beforeend"]) {
      const d = document.createElement("div");
      d.className = "fixture-filler";
      d.style.cssText = "flex:none;height:900px";
      log.insertAdjacentElement(where, d);
    }
  }, sel),
  tallPage: () => ev(() => {
    const d = document.createElement("div");
    d.style.cssText = "height:1400px";
    document.querySelector(".page").append(d);
    const top = document.createElement("div");
    top.style.cssText = "height:700px";
    document.querySelector(".page").prepend(top);
  }),
};
// Hover a row, then check its strip against every text rect of that row (not the strip's own).
const stripClear = (rowSel, i) => ev(([s, n]) => {
  const row = document.querySelectorAll(s)[n];
  const strip = row.querySelector(":scope > .actions");
  if (!strip) return "no strip";
  if (getComputedStyle(strip).visibility !== "visible") return "strip hidden";
  const S = strip.getBoundingClientRect();
  const bad = [];
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
  for (let t = walker.nextNode(); t; t = walker.nextNode()) {
    if (!t.textContent.trim() || strip.contains(t.parentNode)) continue;
    const el = t.parentElement;
    const r = document.createRange();
    r.selectNodeContents(t);
    // Clip each text rect to the element's own box: an ellipsized name only draws inside it.
    let clip = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (cs.overflow === "hidden") clip = { left: clip.left + parseFloat(cs.paddingLeft), right: clip.right - parseFloat(cs.paddingRight), top: clip.top, bottom: clip.bottom };
    for (const q of r.getClientRects()) {
      const x1 = Math.max(q.left, clip.left), x2 = Math.min(q.right, clip.right);
      if (x2 <= x1 || q.width === 0) continue;
      if (x1 < S.right - 0.5 && x2 > S.left + 0.5 && q.top < S.bottom - 0.5 && q.bottom > S.top + 0.5) bad.push(t.textContent.trim().slice(0, 24));
    }
  }
  return bad.length ? bad : true;
}, [rowSel, i]);
async function hoverEachRow(paneSel, label) {
  const n = await ev((s) => [...document.querySelectorAll(`${s} .log .message`)].filter((m) => m.offsetParent).length, paneSel);
  const failures = [];
  for (let i = 0; i < n; i++) {
    const sel = `${paneSel} .log .message`;
    await ev(([s, k]) => document.querySelectorAll(s)[k].scrollIntoView({ block: "center" }), [sel, i]);
    const [x, y] = await ev(([s, k]) => { const r = document.querySelectorAll(s)[k].querySelector(".gutter").getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, [sel, i]);
    await page.mouse.move(x, y);
    await settle();
    const r = await stripClear(sel, i);
    if (r !== true) failures.push([i, r]);
  }
  ok(`B ${label}: every row's strip clears its own text (${n} rows)`, failures.length === 0 && n > 0, failures);
}

/* ===== 1. macOS glyphs ============================================================================= */
await go("#palette", "?mac");
ok("1 ⌃ covered by Noto Sans Symbols, ↩ by Noto Sans Math, ⌘⇧⌥ by Symbols 2", await ev(() =>
  document.fonts.check('14px "Noto Sans Symbols"', "⌃") && document.fonts.check('14px "Noto Sans Math"', "↩") &&
  document.fonts.check('14px "Noto Sans Symbols 2"', "⌘⇧⌥")));
ok("1 mac labels use ⌃ and ↩", await ev(() => document.querySelector("#opt-11 kbd").textContent === "⌃⌘2" && /↩/.test(document.querySelector(".palette-foot").textContent)));

/* ===== A. Palette is modal ========================================================================= */
await go("#palette");
const leftCount0 = await tabCount(".pane:first-of-type");
for (const k of ["Alt+3", "Alt+9", "Control+Tab", "Control+PageDown", "Control+Digit1", "Control+Shift+Digit2", "Control+w", "F6", "Alt+ArrowLeft", "Control+Backslash", "Control+Shift+l", "Control+f", "F3"]) {
  await page.keyboard.press(k);
  await settle();
  const s = await ev(() => ({
    open: !document.getElementById("palette-scrim").hidden,
    dest: document.querySelector(".pane:first-of-type .tab.current").dataset.dest,
    focus: document.activeElement.id, chat: document.getElementById("chat-count").textContent,
    split: document.body.classList.contains("split"), right: document.querySelectorAll(".drive .tab").length,
  }));
  ok(`A ${k} while the palette is open does nothing behind it`, s.open && s.dest === "design-review" && s.focus === "palette-input" && s.chat === "4" && s.right === 2 && (await tabCount(".pane:first-of-type")) === leftCount0 && !/Switching|Insert link/.test(await announced()), s);
}
ok("A Theo never marked read behind the palette (Chat stays 4)", await ev(() => document.getElementById("chat-count").textContent === "4" && !document.querySelector(".theo-opt").hidden));
await page.keyboard.type("eng");
await page.keyboard.press("Backspace");
await page.keyboard.press("Control+a");
await page.keyboard.type("thx");
ok("A the field's own text editing still works (type, Backspace, Ctrl+A)", await ev(() => document.getElementById("palette-input").value === "thx"));
await page.keyboard.press("Control+k");
ok("A Mod+K while open keeps it open and selects the query", await ev(() => { const i = document.getElementById("palette-input"); return !document.getElementById("palette-scrim").hidden && i.selectionStart === 0 && i.selectionEnd === 3; }));
await page.keyboard.press("Control+Shift+m");
ok("A Mod+Shift+M (call control) works while open, focus stays in the field", await ev(() => document.getElementById("mute").getAttribute("aria-pressed") === "true" && document.activeElement.id === "palette-input" && !document.getElementById("palette-scrim").hidden));
await page.keyboard.press("Control+Shift+m");
await page.keyboard.press("Control+a");
await page.keyboard.press("Backspace");
for (const sel of ["#g-you", "#g-docs", ".palette-foot", ".palette-field .hint"]) {
  await page.click(sel);
  ok(`A pointer press on ${sel} keeps focus in the field`, await ev(() => document.activeElement.id === "palette-input" && !document.getElementById("palette-scrim").hidden));
}
await ev(() => { document.getElementById("search").focus(); document.getElementById("composer").focus(); });
ok("A programmatic focus behind the palette can't leave the field", (await active()).id === "palette-input");
await page.keyboard.press("Shift+Tab");
ok("A Shift+Tab stays in the field", (await active()).id === "palette-input");
await ev(() => selectTab(document.querySelector(".theo-tab"), false)); // the model changes behind the scrim
ok("A Theo's tab selected behind the palette: still not read while obscured", await ev(() => document.getElementById("chat-count").textContent === "4"));
await page.keyboard.press("Escape");
await settle();
ok("A closing the palette re-runs the read check (Theo now read)", await ev(() => document.getElementById("chat-count").textContent === "3"));
await go("#palette");
const lbTab = await center('.pane:first-of-type .tab[data-dest="launch-board"] .tab-open');
await page.mouse.click(lbTab[0], lbTab[1]);
ok("A a press on the scrim closes the palette and doesn't click what's behind", !(await paletteOpen()) && (await curDest()) === "design-review");
await go("#palette");
await page.keyboard.press("Control+Shift+f");
ok("A Mod+Shift+F is an allowed transition: palette closes, search focused", !(await paletteOpen()) && (await active()).id === "search");

/* ===== 2. Mod+K, selection ownership (F) and links (I-3) =========================================== */
await go();
await page.focus("#composer");
await page.keyboard.press("Control+k");
ok("2 Ctrl+K in the composer opens the palette", await paletteOpen());
await page.keyboard.press("Escape");
ok("2 Esc returns focus to the composer", (await active()).id === "composer");
await page.keyboard.press("Control+Shift+L");
ok("E Ctrl+Shift+L in the composer is the link command", !(await paletteOpen()) && /Insert link/.test(await announced()));
await ev(() => (document.getElementById("announce").textContent = ""));
await page.keyboard.press("Control+Shift+U");
ok("E Ctrl+Shift+U is not bound (left to GTK/IBus Unicode entry)", (await announced()) === "" && !(await paletteOpen()));
await ev(() => { const i = document.getElementById("composer"); i.value = "see the route notes"; i.setSelectionRange(8, 19); });
await ev(() => { const dt = new DataTransfer(); dt.setData("text/plain", "https://example.com/route"); document.getElementById("composer").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true })); });
ok("2 pasting a URL over selected text links it", /Linked “route notes” to https:\/\/example.com\/route/.test(await announced()));
await page.focus(".drive .page");
await page.keyboard.press("Control+k");
ok("2 Ctrl+K in a Drive doc with a selection is link, not palette", !(await paletteOpen()) && /Insert link on the selection/.test(await announced()));
await page.keyboard.press("Control+Shift+K");
ok("2 Ctrl+Shift+K opens the palette even in a doc selection", await paletteOpen());
await page.keyboard.press("Escape");
await page.keyboard.press("Control+Shift+L");
ok("E Ctrl+Shift+L in the doc links too", !(await paletteOpen()) && /Insert link on the selection/.test(await announced()));
await ev(() => (document.getElementById("announce").textContent = ""));
await page.focus('.tools [aria-label="Insert link"]');
await page.keyboard.press("Control+k");
ok("F Ctrl+K on the doc's own toolbar (Insert link) keeps the selection: link, not palette", !(await paletteOpen()) && /Insert link on the selection/.test(await announced()));
ok("F toolbar link button advertises both keys", await ev(() => document.querySelector('.tools [aria-label="Insert link"]').getAttribute("aria-keyshortcuts") === "Control+Shift+L Control+K"));
await page.focus("#composer");
await page.keyboard.press("Control+k");
ok("F a selection in the other pane's doc never captures Ctrl+K in the composer", await paletteOpen());
await page.keyboard.press("Escape");
await page.focus("#search");
await ev(() => (document.getElementById("announce").textContent = ""));
await page.keyboard.press("Control+Shift+L");
ok("E Ctrl+Shift+L in a plain-text field (search) does nothing", !(await paletteOpen()) && !/Insert link/.test(await announced()));
await ev(() => { document.querySelector(".page .sel").classList.remove("sel"); getSelection().removeAllRanges(); });
await page.focus('.tools [aria-label="Insert link"]');
await page.keyboard.press("Control+k");
ok("F toolbar with an empty doc selection: Ctrl+K opens the palette", await paletteOpen());
await page.keyboard.press("Escape");
await go("", "?mac");
await page.focus("#composer");
await page.keyboard.press("Meta+k");
ok("2 mac: ⌘K in the composer opens the palette", await paletteOpen());
await page.keyboard.press("Escape");
await page.keyboard.press("Control+k");
ok("2 mac: plain ⌃K in the composer stays the field's (kill line)", !(await paletteOpen()));
await page.focus('.tools [aria-label="Insert link"]');
await page.keyboard.press("Meta+k");
ok("F mac: ⌘K on the doc toolbar with a selection is link", !(await paletteOpen()) && /Insert link on the selection/.test(await announced()));
await page.focus("#composer");
await page.keyboard.press("Meta+Shift+L");
ok("E mac: ⇧⌘L in the composer is link", /Insert link/.test(await announced()) && !(await paletteOpen()));

/* E. palette hint follows focus (I-2) */
await go();
await page.focus("#composer");
await page.click(".server");
ok("E switcher hint shows Ctrl+K when focus was in the composer", await ev(() => { const b = document.querySelector("[data-palette-hint]"); return b.querySelector("kbd").textContent === "Ctrl+K" && b.getAttribute("aria-keyshortcuts") === "Control+K" && /Jump to any server or conversation/.test(b.textContent); }));
await page.keyboard.press("Escape");
await page.focus(".drive .page");
await page.click(".server");
ok("E switcher hint shows Ctrl+Shift+K while focus is in a document", await ev(() => { const b = document.querySelector("[data-palette-hint]"); return b.querySelector("kbd").textContent === "Ctrl+Shift+K" && b.getAttribute("aria-keyshortcuts") === "Control+Shift+K"; }));
await page.keyboard.press("Escape");
await go("", "?mac");
await page.focus(".drive .page");
await page.click(".server");
ok("E mac: hint in a document shows ⇧⌘K", await ev(() => document.querySelector("[data-palette-hint] kbd").textContent === "⇧⌘K"));

/* E. IME and exact matching (I-15) */
await go();
await page.focus("#composer");
const fire = (o) => ev((init) => {
  const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  if (init.keyCode) Object.defineProperty(e, "keyCode", { get: () => init.keyCode });
  document.activeElement.dispatchEvent(e);
}, o);
await fire({ key: "k", code: "KeyK", ctrlKey: true, isComposing: true });
ok("E IME composing: Ctrl+K is not a shortcut", !(await paletteOpen()));
await fire({ key: "Process", code: "Digit3", altKey: true, keyCode: 229 });
ok("E IME keyCode 229: Alt+3 doesn't select a tab", (await curDest()) === "design-review");
await fire({ key: "л", code: "KeyK", ctrlKey: true });
ok("E non-Latin layout: Ctrl+(л on the K key) falls back to the physical key", await paletteOpen());
await page.keyboard.press("Escape");
await fire({ key: "k", code: "KeyK", ctrlKey: true, metaKey: true });
ok("E exact sets: Ctrl+Win+K is not Ctrl+K", !(await paletteOpen()));
await page.keyboard.press("Control+Alt+t");
ok("E exact sets: Ctrl+Alt+T (AltGr on Windows) opens nothing", !(await paletteOpen()));
await page.keyboard.press("Control+Alt+Digit2");
ok("A4 Ctrl+Alt+2 ignored", !/Switching/.test(await announced()));
await page.keyboard.press("Control+Shift+Digit2");
ok("A4 Ctrl+Shift+2 → North Bay", (await announced()) === "Switching to North Bay");
await go("", "?mac");
await page.focus("#composer");
await fire({ key: "¡", code: "Digit1", metaKey: true, altKey: true });
ok("E mac: ⌥⌘1 matches by physical key though ⌥ types ¡ (rail → Chat)", await ev(() => document.querySelector('.rail [data-feature="chat"]').getAttribute("aria-current") === "page" && document.activeElement.id === "composer"));
await page.keyboard.press("Meta+k");
await page.keyboard.type("q3");
await fire({ key: "Enter", code: "Enter", isComposing: true });
ok("E IME composing in the palette: Enter doesn't activate", await paletteOpen());
await page.keyboard.press("Escape");

/* ===== 3 / G. Menus ================================================================================ */
await go();
await page.click(".server");
ok("3 switcher opens with focus on the checked item", await ev(() => document.activeElement.getAttribute("aria-checked") === "true" && document.activeElement.closest("#switcher") !== null));
ok("3 no second ring: composer frame not ringed while menu open", await ev((acc) => getComputedStyle(document.querySelector(".compose")).borderColor !== acc, ACCENT));
await page.keyboard.press("ArrowDown");
ok("3 ArrowDown moves within the menu", (await active()).text.startsWith("NB"));
await page.keyboard.press("End");
ok("3 End jumps to the last item", await ev(() => document.activeElement.closest(".hint-row") !== null));
await page.keyboard.press("Escape");
ok("3 Esc closes and returns focus to the server button", await ev(() => document.getElementById("switcher").hidden && document.activeElement.classList.contains("server")));
await page.keyboard.press("ArrowUp");
ok("G ↑ on the focused menu button opens on the last item", await ev(() => !document.getElementById("switcher").hidden && document.activeElement.closest(".hint-row") !== null));
await page.keyboard.press("Escape");
await page.focus(".rail .user");
await page.keyboard.press("ArrowDown");
ok("G ↓ on the account button opens on the first item (not the checked one)", await ev(() => !document.getElementById("account").hidden && /Set a status message/.test(document.activeElement.textContent)));
await page.keyboard.press("Escape");
await page.click(".rail .user");
await page.keyboard.press("s");
ok("G type-ahead: s → Speaker (next match after Online)", /Speaker/.test((await active()).text));
await page.keyboard.press("s");
ok("G type-ahead: s again cycles → Show server list", /Show server list/.test((await active()).text));
await page.waitForTimeout(600);
await page.keyboard.type("si", { delay: 40 });
ok("G type-ahead: prefix 'si' → Sign out", /Sign out/.test((await active()).text));
await page.waitForTimeout(600);
await page.keyboard.press("d");
ok("G type-ahead: d → Do not disturb (wraps)", /Do not disturb/.test((await active()).text));
await page.mouse.move(5, 895);
await page.mouse.move(1400, 400);
ok("G pointer movement alone never dismisses a menu", await ev(() => !document.getElementById("account").hidden));
await ev(() => window.dispatchEvent(new Event("blur")));
ok("G window blur dismisses the menu and focus returns to its opener", await ev(() => document.getElementById("account").hidden && document.activeElement === document.querySelector(".rail .user")));
await page.click(".elsewhere");
ok("3 elsewhere chip opens the switcher with focus on the checked item", await ev(() => !document.getElementById("switcher").hidden && document.activeElement.getAttribute("aria-checked") === "true"));
await page.keyboard.press("Escape");
ok("3 Esc returns focus to the elsewhere chip (its opener)", await ev(() => document.activeElement.classList.contains("elsewhere")));
await page.click(".rail .user");
ok("3 account opens with focus on the checked status (Online)", await ev(() => document.activeElement.textContent.trim().startsWith("Online")));
await page.keyboard.press("Tab");
ok("3 Tab closes the account menu and continues from its button", await ev(() => document.getElementById("account").hidden && document.activeElement !== document.body && !document.activeElement.closest("#account")));
await page.click(".server");
await ev(() => document.getElementById("composer").focus());
ok("3 focus leaving the switcher closes it", await ev(() => document.getElementById("switcher").hidden && document.querySelector(".server").getAttribute("aria-expanded") === "false"));
await page.click(".server");
await page.mouse.click(700, 600);
ok("G a pointer press outside menu and opener closes it", await ev(() => document.getElementById("switcher").hidden));
await page.click(".compose .add");
await page.keyboard.press("Tab");
ok("3 Tab closes the composer menu", await ev(() => document.getElementById("compose-menu").hidden));
await page.click(".server");
await page.keyboard.press("End");
await page.keyboard.press("Enter");
ok("G switcher footer opens the jump palette", await paletteOpen());
await page.keyboard.press("Escape");
ok("G return target inside a closed menu resolves to its opener (server button)", await ev(() => document.activeElement === document.querySelector(".server")));
for (const h of ["#switcher", "#account", "#compose-menu"]) {
  await go(h);
  ok(`3 ${h}: focus is in the menu, composer has no ring`, await ev((acc) => !!document.activeElement.closest(".popover") && getComputedStyle(document.querySelector(".compose")).borderColor !== acc, ACCENT));
}
await go("#compose-menu");
ok("G #compose-menu focuses the first item, as a real open does", (await active()).text === "Upload a file");

/* ===== 4 / C. Palette activation ================================================================== */
await go();
await page.click(".pane:first-of-type .toggle-list");
ok("4 setup: left directory collapsed", await ev(() => document.getElementById("directory-1").hidden));
const id0 = await ev(() => document.querySelector(".pane:first-of-type .tab.current").dataset.tab);
await page.keyboard.press("Control+k");
await page.keyboard.type("engineering");
await page.keyboard.press("Enter");
let a = await active();
ok("C Enter on a Chat destination from a Chat tab navigates in place (same tab id)", (await ev(() => { const t = document.querySelector(".pane:first-of-type .tab.current"); return [t.dataset.tab, t.dataset.dest, document.querySelectorAll(".pane:first-of-type .tab").length]; })).join() === [id0, "engineering", 4].join());
ok("C in place: focus lands on the composer, renamed for the destination", a.id === "composer" && a.label === "Message #engineering", a);
ok("C in place: title, heading and directory selection follow", await ev(() => document.querySelector(".pane:first-of-type .tab.current .tab-open span").textContent === "engineering" && document.querySelector(".pane:first-of-type .conversation h1").textContent === "engineering" && document.querySelector('#directory-1 [data-dest="engineering"]').getAttribute("aria-current") === "page" && !document.querySelector('#directory-1 [data-dest="design-review"]').hasAttribute("aria-current")));
ok("C in place: rail aria-current stays Chat; history has a back entry", await ev(() => document.querySelector('.rail [data-feature="chat"]').getAttribute("aria-current") === "page" && !document.querySelector('header [aria-label="Back"]').disabled && document.querySelector('header [aria-label="Forward"]').disabled));
await page.keyboard.press("Alt+ArrowLeft");
ok("C Back returns the same tab to design-review; Forward becomes live", (await curDest()) === "design-review" && (await ev(() => !document.querySelector('header [aria-label="Forward"]').disabled && document.activeElement.id === "composer")));
await page.keyboard.press("Alt+ArrowRight");
ok("C Forward goes to engineering again", (await curDest()) === "engineering");
await page.keyboard.press("Control+k");
ok("4 reopening clears the previous query", await ev(() => document.getElementById("palette-input").value === "" && !document.querySelector(".palette-empty").offsetParent));
await page.keyboard.type("theo");
await page.keyboard.press("Enter");
a = await active();
ok("4 Theo: Enter selects his open tab (reuse beats in place)", a.cls.includes("tab-open") && a.text === "Theo Park" && (await ev(() => document.querySelector(".theo-tab").classList.contains("current"))), a);
await go("#focus-right");
const r0 = await tabCount(".drive");
await page.keyboard.press("Control+Shift+K"); // Ctrl+K in the doc is link: it has a selection (I-2)
await page.keyboard.type("nina");
await page.keyboard.press("Enter");
ok("C Enter on a Chat destination from a Drive tab opens a new tab after it (not in place)", (await tabCount(".drive")) === r0 + 1 && (await ev(() => { const tabs = [...document.querySelectorAll(".drive .tab")]; const cur = document.querySelector(".drive .tab.current"); return cur.dataset.dest === "nina" && tabs.indexOf(cur) === 1 && tabs[0].dataset.dest === "q3"; })));
await go();
const l0 = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.keyboard.press("Enter");
ok("4 Enter on Launch board (already open) selects its tab, adds none", (await tabCount(".pane:first-of-type")) === l0 && (await curDest()) === "launch-board");
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.keyboard.press("Control+Enter");
ok("4 Mod+Enter always opens a new tab in the focused pane", (await tabCount(".pane:first-of-type")) === l0 + 1 && (await ev(() => { const c = document.querySelector(".pane:first-of-type .tab.current"); return c.dataset.dest === "launch-board" && !c.hasAttribute("data-drawn") && document.activeElement === c.querySelector(".tab-open"); })));
await page.keyboard.press("Control+k");
await page.keyboard.type("general");
await page.keyboard.press("Shift+Enter");
ok("4 Shift+Enter opens in the other pane and focuses it", (await tabCount(".drive")) === 3 && (await ev(() => document.querySelector(".drive").classList.contains("focused") && document.querySelector(".drive .tab.current").dataset.dest === "general" && document.activeElement.closest(".drive") !== null)));
await go("#palette");
await page.keyboard.press("Escape");
a = await active();
ok("4 #palette loaded directly: Esc returns focus to the current tab", a.cls.includes("tab-open") && a.text === "design-review", a);

/* C. reuse searches folded tabs and reveals the winner */
await go();
await fx.narrow(900);
await settle();
const folded = await ev(() => [...document.querySelectorAll(".pane:first-of-type .tab.folded")].map((t) => t.dataset.dest));
ok("C fixture: narrow left pane folds tabs into All tabs", folded.includes("field-trip"), folded);
ok("C All tabs names the folded count", await ev(() => /All tabs, \d more/.test(document.querySelector(".pane:first-of-type .all-tabs").getAttribute("aria-label"))));
const lf = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+k");
await page.keyboard.type("field trip");
await page.keyboard.press("Enter");
ok("C Enter reuses the folded Field trip tab (no new tab) and reveals it", (await tabCount(".pane:first-of-type")) === lf && (await ev(() => { const t = document.querySelector('.pane:first-of-type .tab[data-dest="field-trip"]'); return t.classList.contains("current") && !t.classList.contains("folded") && t.offsetParent !== null; })));
ok("C the revealed tab fits: the strip doesn't overflow", await ev(() => { const s = document.querySelector(".pane:first-of-type .tabs"); const tabs = [...s.querySelectorAll(".tab")].filter((t) => t.offsetParent); return tabs.every((t) => t.getBoundingClientRect().right <= s.querySelector(".tab ~ button").getBoundingClientRect().left + 0.5); }));
await page.keyboard.press("Alt+1");
await page.click('.rail [data-feature="notes"]');
ok("C rail click finds the folded Notes tab and reveals it", (await tabCount(".pane:first-of-type")) === lf && (await curDest()) === "field-trip");
await page.keyboard.press("Alt+1");
await page.click(".pane:first-of-type .all-tabs");
ok("C All tabs menu lists every logical tab, current checked", await ev(() => { const items = [...document.querySelectorAll("#all-tabs [role=menuitemradio]")]; const tabs = [...document.querySelectorAll(".pane:first-of-type .tab")]; return !document.getElementById("all-tabs").hidden && items.length === tabs.length && items.filter((i) => i.getAttribute("aria-checked") === "true").length === 1 && items[0].getAttribute("aria-checked") === "true" && document.activeElement === items[0]; }));
ok("C All tabs: only the current tab's check is drawn", await ev(() => [...document.querySelectorAll("#all-tabs .check-i")].filter((c) => getComputedStyle(c).visibility === "visible").length === 1));
await page.keyboard.press("End");
await page.keyboard.press("Enter");
ok("C All tabs: choosing a folded tab reveals and selects it", await ev(() => { const t = [...document.querySelectorAll(".pane:first-of-type .tab")].at(-1); return t.classList.contains("current") && !t.classList.contains("folded") && document.getElementById("all-tabs").hidden; }));

/* C. new-tab palette */
await go();
await page.focus("#composer");
const ln = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+t");
ok("C Mod+T opens the new-tab palette: named, footer, no servers", await ev(() => {
  const d = document.querySelector(".palette"), foot = [...document.querySelectorAll(".palette-foot > span")].filter((s) => !s.hidden).map((s) => s.textContent).join("|");
  return d.getAttribute("aria-label") === "Open in new tab" && /Enter\s*Open in new tab/.test(foot) && !/New tab$|Ctrl\+Enter/.test(foot) && document.querySelector('[aria-labelledby="g-servers"]').hidden;
}));
ok("C new-tab mode hides the 'Open in left pane' hint (Enter makes a new tab)", await ev(() => document.querySelector("#opt-6 .meta").hidden));
ok("C new-tab combobox name",(await page.getByRole("combobox", { name: "Open a conversation or document in a new tab", exact: true }).count()) === 1);
await page.keyboard.type("launch");
await page.keyboard.press("Enter");
ok("C new-tab Enter always creates a new selected tab, even though Launch board is open", (await tabCount(".pane:first-of-type")) === ln + 1 && (await ev(() => { const c = document.querySelector(".pane:first-of-type .tab.current"); return c.dataset.dest === "launch-board" && document.querySelectorAll('.pane:first-of-type .tab[data-dest="launch-board"]').length === 2; })));
await page.keyboard.press("Control+k");
ok("C the next Mod+K is the jump palette again", await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Jump to" && !document.querySelector('[aria-labelledby="g-servers"]').hidden && !document.querySelector("#opt-6 .meta").hidden));
await page.keyboard.press("Escape");
const rn = await tabCount(".drive");
await page.click('.drive .tabs [aria-label="New tab"]');
ok("C the right strip's + opens the new-tab palette", await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Open in new tab"));
await page.keyboard.press("Escape");
ok("C Esc returns focus to that + button", await ev(() => document.activeElement === document.querySelector('.drive .tabs [aria-label="New tab"]')));
await page.click('.drive .tabs [aria-label="New tab"]');
await page.keyboard.type("general");
await page.keyboard.press("Enter");
ok("C + of the right pane: Enter adds the tab in that pane (its origin)", (await tabCount(".drive")) === rn + 1 && (await ev(() => document.querySelector(".drive .tab.current").dataset.dest === "general" && document.querySelector(".drive").classList.contains("focused"))));
await go("#new-tab");
ok("C #new-tab state: new-tab palette open, focus in its field", (await paletteOpen()) && (await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Open in new tab" && document.activeElement.id === "palette-input")));

/* ===== 5 / E. Tab keys ============================================================================= */
await go("#chat-split");
await page.focus("#composer");
await page.keyboard.press("Alt+3");
ok("5 Alt+3 in split selects the 3rd *visible* tab (Field trip, Theo's is hidden)", (await curDest()) === "field-trip");
ok("5 aria-keyshortcuts follow visible tabs; the last tab also carries Alt+9", await ev(() => document.querySelector('.pane:first-of-type .tab[data-dest="field-trip"] .tab-open').getAttribute("aria-keyshortcuts") === "Alt+3 Alt+9" && !document.querySelector(".pane:first-of-type .theo-tab")));
await go();
await page.focus("#composer");
await page.keyboard.press("Control+Tab");
ok("5 Ctrl+Tab from the content counts from the selected tab", (await curDest()) === "launch-board");
await page.keyboard.press("Control+Shift+Tab");
ok("5 Ctrl+Shift+Tab from the strip goes back", (await curDest()) === "design-review");
await page.keyboard.press("Control+PageDown");
ok("E Ctrl+PageDown: next tab", (await curDest()) === "launch-board");
await page.keyboard.press("Control+PageUp");
ok("E Ctrl+PageUp: previous tab", (await curDest()) === "design-review");
await page.keyboard.press("Control+PageUp");
ok("E Ctrl+PageUp wraps to the last tab", (await curDest()) === "field-trip");
await go();
await fx.narrow(900);
await settle();
await page.focus("#composer");
await page.keyboard.press("Alt+9");
ok("E Alt+9 selects the last logical tab even though it was folded, and reveals it", await ev(() => { const t = document.querySelector('.pane:first-of-type .tab[data-dest="field-trip"]'); return t.classList.contains("current") && !t.classList.contains("folded"); }));
const vis = await ev(() => [...document.querySelectorAll(".pane:first-of-type .tab")].filter((t) => !t.classList.contains("folded")).map((t) => t.dataset.dest));
await page.keyboard.press("Alt+2");
ok("E Alt+2 counts visible tabs only", (await curDest()) === vis[1], vis);
await page.keyboard.press("Alt+8");
ok("E Alt+8 with fewer visible tabs does nothing", (await curDest()) === vis[1]);
await go("", "?mac");
await page.focus("#composer");
await page.keyboard.press("Meta+Shift+BracketRight");
ok("E mac ⇧⌘]: next tab", (await curDest()) === "launch-board");
await page.keyboard.press("Meta+Shift+BracketLeft");
ok("E mac ⇧⌘[: previous tab", (await curDest()) === "design-review");
await page.keyboard.press("Meta+9");
ok("E mac ⌘9: last tab", (await curDest()) === "field-trip");
await page.keyboard.press("Control+PageDown");
ok("E mac: Ctrl+PageDown is not bound", (await curDest()) === "field-trip");
ok("A3 mac aria: rail Meta+Alt+1, search Meta+Shift+F, tab1 Meta+1", await ev(() => document.querySelector('.rail [data-feature="chat"]').getAttribute("aria-keyshortcuts") === "Meta+Alt+1" && document.getElementById("search").getAttribute("aria-keyshortcuts") === "Meta+Shift+F" && document.querySelector(".tab-open").getAttribute("aria-keyshortcuts") === "Meta+1"));
const head = readFileSync(FILE, "utf8").split("-->")[0];
ok("E the shortcut table names every platform key", ["Ctrl+PageDown", "⇧⌘]", "⌘⌥→ / ⌘⌥←", "F6 / Shift+F6", "Ctrl+Shift+L", "⇧⌘L", "Alt+1…8", "⌘1…8", "Alt+9", "Ctrl+Shift+U (GTK/IBus Unicode entry)", "isComposing"].every((s) => head.includes(s)));
ok("E I-7 names the tab modifier explicitly (no 'Mod+1…9 (Alt…)')", !/Mod\+1…9 \(Alt/.test(head) && /tab-number modifier/.test(head));

/* ===== 6 / I. Directory ============================================================================ */
await go("#chat-split-list");
ok("6 setup: overlay open, focus in its filter", await ev(() => !document.getElementById("directory-2").hidden && document.activeElement.closest("#directory-2") !== null));
let reachedCovered = false;
for (let i = 0; i < 30; i++) {
  await page.keyboard.press("Tab");
  const s = await ev(() => ({ open: !document.getElementById("directory-2").hidden, play: !!document.activeElement.closest(".voice"), inside: !!document.activeElement.closest("#directory-2, .chat2 .toggle-list") }));
  if (s.open && !s.inside) reachedCovered = true;
  if (s.play && s.open) reachedCovered = true;
  if (!s.open) break;
}
ok("6 Tab never reaches a covered control; leaving the overlay closes it", !reachedCovered && (await ev(() => document.getElementById("directory-2").hidden)));
await go("#chat-split-list");
await page.keyboard.press("Escape");
ok("6 Esc closes the overlay and focuses its toggle", await ev(() => document.getElementById("directory-2").hidden && document.activeElement === document.querySelector(".chat2 .toggle-list")));
const tg = await center(".chat2 .toggle-list");
await page.mouse.click(tg[0], tg[1]);
ok("6 toggle reopens; it stays topmost at its own spot", await ev(([x, y]) => !document.getElementById("directory-2").hidden && document.elementFromPoint(x, y).closest(".toggle-list") === document.querySelector(".chat2 .toggle-list"), tg));
ok("I the overlay never writes the preference", await ev(() => Object.keys(localStorage).filter((k) => k.startsWith("aulora.dir.")).length === 0));
await go();
const key = await ev(() => `aulora.dir.${document.querySelector(".pane:first-of-type .tab.current").dataset.tab}`);
ok("I default: preference open, nothing stored", await ev((k) => !document.getElementById("directory-1").hidden && localStorage.getItem(k) === null, key));
await fx.narrow(760);
await settle();
ok("I narrow (constraint): collapsed whatever the preference, preference untouched", await ev((k) => document.getElementById("directory-1").hidden && document.getElementById("directory-1").classList.contains("overlay") && localStorage.getItem(k) === null, key));
await page.click(".pane:first-of-type .toggle-list");
ok("I narrow: the toggle opens a temporary overlay, still no write", await ev((k) => !document.getElementById("directory-1").hidden && document.getElementById("directory-1").classList.contains("overlay") && localStorage.getItem(k) === null, key));
await fx.narrow(568);
await settle();
ok("I widened: overlay gone, docked again with the stored preference (open)", await ev(() => !document.getElementById("directory-1").hidden && !document.getElementById("directory-1").classList.contains("overlay")));
await page.click(".pane:first-of-type .toggle-list");
ok("I docked: the toggle writes the per-tab preference (closed)", await ev((k) => document.getElementById("directory-1").hidden && localStorage.getItem(k) === "0", key));
await fx.narrow(760);
await settle();
await fx.narrow(568);
await settle();
ok("I narrow → wide restores the stored preference (still closed)", await ev(() => document.getElementById("directory-1").hidden && !document.getElementById("directory-1").classList.contains("overlay")));
await page.click(".theo-tab .tab-open");
ok("I preference is per tab: Theo's tab in the same pane shows its own (open)", await ev(() => !document.getElementById("directory-1").hidden));
await page.click('.pane:first-of-type .tab[data-dest="design-review"] .tab-open');
ok("I back on design-review: its preference (closed) applies again", await ev(() => document.getElementById("directory-1").hidden));
await go("", "", { keepStorage: true });
ok("A5 stored per-tab preference read on load", await ev(() => document.getElementById("directory-1").hidden));
await page.keyboard.press("Control+k");
await page.keyboard.type("general");
await page.keyboard.press("Control+Enter");
ok("I a new Chat tab copies its source tab's preference (closed)", await ev(() => localStorage.getItem(`aulora.dir.${document.querySelector(".pane:first-of-type .tab.current").dataset.tab}`) === "0"));
await ev(() => localStorage.clear());
await go("#server-list");
ok("A5 left pane stays wide with server list", await ev(() => !document.getElementById("directory-1").hidden));

/* ===== 7. Rail click ============================================================================== */
await go();
let L = await tabCount(".pane:first-of-type");
await page.click('.rail [data-feature="board"]');
ok("7 Board: selects the existing non-current Launch board tab, no new tab", (await tabCount(".pane:first-of-type")) === L && (await curDest()) === "launch-board" && (await ev(() => document.querySelector('.rail [data-feature="board"]').getAttribute("aria-current") === "page")));
await page.click('.rail [data-feature="drive"]');
ok("7 Drive: focuses the open Drive tab in the other pane", await ev(() => document.activeElement.classList.contains("page") && document.querySelector(".drive").classList.contains("focused")));
const R = await tabCount(".drive");
await page.click('.rail [data-feature="calendar"]');
ok("7 Calendar: none open, so a new tab opens in the focused pane", (await tabCount(".drive")) === R + 1 && (await ev(() => document.querySelector(".drive .tab.current").dataset.feature === "calendar")));
await page.click('.rail [data-feature="calendar"]');
ok("7 Calendar again: reuses that tab", (await tabCount(".drive")) === R + 1);
await go("#chat-split");
await page.focus("#composer-theo");
await page.click('.rail [data-feature="chat"]');
ok("7 Chat with both panes on Chat: prefers the focused (right) pane", await ev(() => document.querySelector(".chat2").classList.contains("focused") && document.activeElement.id === "composer-theo"));
await page.focus("#composer");
await page.click('.rail [data-feature="drive"]');
ok("7 Drive from the left pane: picks the right pane's MRU Drive tab, adds none", await ev(() => document.querySelectorAll(".chat2 .tab").length === 3 && document.querySelector(".chat2").classList.contains("focused") && document.querySelector(".chat2 .tab.current").dataset.feature === "drive"));
await go();
L = await tabCount(".pane:first-of-type");
await page.click('.rail [data-feature="board"]', { modifiers: ["Control"] });
ok("7 Mod-click opens a new tab even though one exists", (await tabCount(".pane:first-of-type")) === L + 1);

/* ===== D. Panes: single-pane, closing, focus memory (I-14) ========================================= */
await go("#single-pane");
ok("D #single-pane: one live pane, full width", await ev(() => [...document.querySelectorAll(".pane")].filter((p) => p.offsetParent).length === 1 && document.querySelector(".pane").getBoundingClientRect().width > 1300));
await page.keyboard.press("Control+k");
await page.keyboard.type("q3");
await page.keyboard.press("Shift+Enter");
ok("D single pane: Shift+Enter opens a split to the right and focuses it", await ev(() => { const l = document.querySelector(".pane").getBoundingClientRect(), d = document.querySelector(".drive"); const r = d.getBoundingClientRect(); return d.offsetParent !== null && r.left >= l.right - 1 && d.classList.contains("focused") && !document.body.classList.contains("single") && document.querySelectorAll(".drive .tab").length === 1 && document.querySelector(".drive .tab.current").dataset.dest === "q3" && document.activeElement.classList.contains("page"); }));
await go("#single-pane");
await page.click('.rail [data-feature="drive"]', { modifiers: ["Shift"] });
ok("D single pane: Shift-click on the rail opens a split to the right", await ev(() => document.querySelector(".drive").offsetParent !== null && document.querySelector(".drive .tab.current").dataset.feature === "drive" && document.querySelector(".drive").classList.contains("focused")));
await go("#single-pane");
await page.keyboard.press("Control+k");
await page.keyboard.type("nina");
await page.click("#opt-7", { modifiers: ["Shift"] });
ok("D single pane: Shift-click on a palette option opens a split too (a chat pane, for Nina's DM)", await ev(() => document.querySelector(".chat2").offsetParent !== null && document.querySelector(".chat2 .tab.current").dataset.dest === "nina"));
await go("#chat-split");
const c2 = await tabCount(".chat2");
await page.click('#directory-1 [data-dest="theo"]', { modifiers: ["Shift"] });
ok("D Shift-click reuses the other pane's existing tab (Theo), as Shift+Enter does", (await tabCount(".chat2")) === c2 && (await ev(() => document.querySelector(".chat2 .tab.current").dataset.dest === "theo" && document.querySelector(".chat2").classList.contains("focused"))));
await go();
await page.click('.rail [data-feature="drive"]', { modifiers: ["Shift"] });
ok("D Shift-click on the rail reuses the other pane's Drive tab", (await tabCount(".drive")) === 2);
await go();
await page.click('#directory-1 [data-dest="general"]');
ok("D directory row click navigates its own tab in place", (await curDest()) === "design-review" ? false : (await curDest()) === "general" && (await tabCount(".pane:first-of-type")) === 4 && (await active()).id === "composer");
await go();
await page.click(".theo-tab .tab-open");
await page.click('.pane:first-of-type .tab[data-dest="field-trip"] .tab-open');
await page.click('.pane:first-of-type .tab[data-dest="launch-board"] .tab-open');
await page.keyboard.press("Control+w");
ok("D Mod+W selects the most recently used tab (Field trip), focus on its tab button (closed from the strip)", (await curDest()) === "field-trip" && (await ev(() => document.activeElement === document.querySelector('.pane:first-of-type .tab.current .tab-open') && !document.querySelector('.pane:first-of-type [data-dest="launch-board"]'))));
await go();
await page.focus(".drive .page");
await page.keyboard.press("Control+Enter"); // not a binding: no-op
await page.keyboard.press("Control+Shift+K");
await page.keyboard.type("launch");
await page.keyboard.press("Control+Enter");
await ev(() => document.querySelectorAll(".drive .tab").forEach((t) => { delete t.dataset.used; })); // no MRU history (restored session)
await page.keyboard.press("Control+w");
ok("D with no MRU history, Mod+W selects the left neighbour (Q3), not the right", (await curDest(".drive")) === "q3");
await go();
await page.focus("#composer");
await page.click('.drive .tab.current .close');
await page.click('.drive .tab.current .close');
ok("D closing a pane's last tab unsplits: the other pane takes the width and is focused", await ev(() => document.querySelector(".drive").offsetParent === null && document.body.classList.contains("single") && document.querySelector(".pane").getBoundingClientRect().width > 1300 && document.querySelector(".pane").classList.contains("focused")));
ok("D …and restores that pane's last focused element (the composer)", (await active()).id === "composer");
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
ok("D single pane: closing the last tab shows the empty state, never closes the window", await ev(() => { const p = document.querySelector(".pane"); return p.offsetParent !== null && p.classList.contains("empty") && document.querySelectorAll(".pane:first-of-type .tab").length === 0 && document.activeElement === p.querySelector(".pane-empty button") && !document.querySelector('.rail [aria-current="page"][data-feature]'); }));
await shot("empty-pane.png");
await page.keyboard.press("Control+w");
ok("D Mod+W in an empty pane does nothing", await ev(() => document.querySelector(".pane").classList.contains("empty")));
await page.keyboard.press("Enter");
ok("D the empty state's button opens the new-tab palette", await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Open in new tab"));
await page.keyboard.type("general");
await page.keyboard.press("Enter");
ok("D …and Enter fills the pane again", await ev(() => !document.querySelector(".pane").classList.contains("empty") && document.querySelector(".pane .tab.current").dataset.dest === "general"));
await go();
await page.focus("#composer");
await page.focus(".drive .check:nth-of-type(2)");
const checkSel = await ev(() => document.activeElement.textContent.trim().slice(0, 20));
await page.keyboard.press("F6");
ok("D F6 restores the left pane's last focused element (composer)", (await active()).id === "composer");
await page.keyboard.press("F6");
ok("D F6 back restores the checklist item, not the page", (await active()).text.startsWith(checkSel));
await page.keyboard.press("Shift+F6");
ok("D Shift+F6 cycles back", (await active()).id === "composer");
await go("", "?mac");
await page.focus("#composer");
await page.keyboard.press("F6");
ok("D mac: F6 is not bound", (await active()).id === "composer");
await page.keyboard.press("Meta+Alt+ArrowRight");
ok("D mac: ⌘⌥→ focuses the pane on the right", await ev(() => document.querySelector(".drive").classList.contains("focused") && document.activeElement.closest(".drive") !== null));
await page.keyboard.press("Meta+Alt+ArrowRight");
ok("D mac: ⌘⌥→ at the right edge doesn't wrap", await ev(() => document.querySelector(".drive").classList.contains("focused")));
await page.keyboard.press("Meta+Alt+ArrowLeft");
ok("D mac: ⌘⌥← back to the left pane, composer restored", (await active()).id === "composer");

/* ===== 8. Shared composer menu ===================================================================== */
await go("#chat-split");
await page.click(".chat2 .compose .add");
ok("8 Theo's + opens the shared menu, focus on its first item", await ev(() => !document.getElementById("compose-menu").hidden && document.activeElement.closest("#compose-menu") !== null && document.querySelector(".chat2 .add").getAttribute("aria-expanded") === "true"));
ok("8 menu anchored to that + (left edges, above its composer)", await ev(() => {
  const m = document.getElementById("compose-menu").getBoundingClientRect(), b = document.querySelector(".chat2 .add").getBoundingClientRect(), c = document.querySelector(".chat2 .compose").getBoundingClientRect();
  return Math.abs(m.left - b.left) <= 1 && Math.abs(c.top - m.bottom - 8) <= 1 && m.right <= 1440;
}));
await page.keyboard.press("End");
await page.keyboard.press("Enter");
ok("8 Record a voice message works from Theo's DM", await ev(() => /Recording a voice message for Theo Park/.test(document.getElementById("announce").textContent) && document.activeElement.id === "composer-theo" && document.getElementById("compose-menu").hidden));
await page.click(".pane:first-of-type .compose .add");
ok("8 the same menu re-anchors to the left composer's +", await ev(() => Math.abs(document.getElementById("compose-menu").getBoundingClientRect().left - document.querySelector(".pane:first-of-type .add").getBoundingClientRect().left) <= 1));
await page.keyboard.press("Escape");
ok("8 Escape returns focus to the + that opened it", await ev(() => document.activeElement === document.querySelector(".pane:first-of-type .add")));

/* ===== 9 / B. Action strip ========================================================================= */
await go();
ok("B grouped row: the strip's bottom edge meets the top of the first line", await ev(() => {
  const row = document.getElementById("offline-maps"), s = row.querySelector(".actions").getBoundingClientRect();
  const r = document.createRange(); r.selectNodeContents(row.querySelector("p"));
  const first = r.getClientRects()[0];
  const lineTop = row.getBoundingClientRect().top + parseFloat(getComputedStyle(row).paddingTop);
  return Math.abs(s.bottom - lineTop) <= 0.5 && s.bottom <= first.top + 0.5 ? true : [s.bottom, lineTop, first.top];
}));
const mira = await center('.message[aria-label^="Mira"] .body p');
await page.mouse.move(mira[0], mira[1]);
ok("9 head row: strip docks flush at the row's top-right", await ev(() => { const row = document.querySelector('.message[aria-label^="Mira"]'), s = row.querySelector(".actions").getBoundingClientRect(), rr = row.getBoundingClientRect(); return getComputedStyle(row.querySelector(".actions")).visibility === "visible" && s.top === rr.top && s.right === rr.right; }));
ok("B head row: the name line reserves the strip's footprint (+8px)", await ev(() => { const row = document.querySelector('.message[aria-label^="Mira"]'), h = row.querySelector("h2"), s = row.querySelector(".actions").getBoundingClientRect(); const end = h.getBoundingClientRect().right - parseFloat(getComputedStyle(h).paddingRight); return Math.abs(s.left - end - 8) <= 0.5 ? true : [s.left, end]; }));
await hoverEachRow(".pane:first-of-type", "default left pane");
ok("B Theo's DM rows all have action strips", await ev(() => [...document.querySelectorAll(".chat2 .log .message")].every((m) => m.querySelector(":scope > .actions [aria-label='React']") && m.querySelector(":scope > .actions [aria-label='More actions']"))));
await go("#chat-split");
await hoverEachRow(".chat2", "#chat-split right pane (Theo's DM)");
await page.focus('.chat2 .message[aria-label^="Theo Park, 10:30"]');
await page.keyboard.press("Tab");
ok("B Theo's DM: Tab from a message reaches its own strip (React), strip visible", await ev(() => { const a = document.activeElement; return a.getAttribute("aria-label") === "React" && a.closest(".message")?.getAttribute("aria-label").startsWith("Theo Park, 10:30") && getComputedStyle(a.closest(".actions")).visibility === "visible"; }));
await page.keyboard.press("Tab");
await page.keyboard.press("Tab");
ok("B …then Reply in thread → More actions", (await active()).label === "More actions");
await go();
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: full-width first lines + long names, left pane");
ok("B fixture: long names truncate before the strip (ellipsis)", await ev(() => [...document.querySelectorAll(".pane:first-of-type .message h2")].every((h) => h.scrollWidth > h.clientWidth && getComputedStyle(h).textOverflow === "ellipsis")));
await go("#chat-split");
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, #chat-split left pane");
await hoverEachRow(".chat2", "fixture: long lines, #chat-split right pane");
await go();
await fx.longLines();
await fx.narrow(900);
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, narrow left pane (476px)");
await go("#doc-left");
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, chat in the right-hand slot (#doc-left)");
await go();
await fx.longLines();
await fx.tallLog();
await settle();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top - 2; });
await settle();
const om = await ev(() => { const r = document.querySelector("#offline-maps .gutter").getBoundingClientRect(); return [r.left + 4, r.top + r.height / 2]; });
await page.mouse.move(om[0], om[1]);
await settle();
ok("B flip: grouped row at the top of the viewport flips its strip below its last line", await ev(() => {
  const row = document.getElementById("offline-maps"), s = row.querySelector(".actions").getBoundingClientRect(), log = row.closest(".log").getBoundingClientRect();
  const r = document.createRange(); r.selectNodeContents(row.querySelector("p")); const last = [...r.getClientRects()].at(-1);
  return row.classList.contains("strip-below") && s.top >= last.bottom - 0.5 && s.top >= log.top && s.bottom <= log.bottom ? true : [row.className, s.top, last.bottom];
}));
ok("B flip: still clear of the row's text", (await stripClear("#offline-maps", 0)) === true);
await ev(() => { document.querySelector(".pane:first-of-type .log").scrollTop -= 200; });
await settle();
await page.mouse.move(om[0], om[1] + 200);
await settle();
ok("B scrolled back down: lifted again", await ev(() => !document.getElementById("offline-maps").classList.contains("strip-below")));

/* ===== 10. Close slot ============================================================================== */
await go();
const lbW = await ev(() => document.querySelector('[data-dest="launch-board"]').getBoundingClientRect().width);
const lb = await center('[data-dest="launch-board"] .tab-open');
await page.mouse.move(lb[0], lb[1]);
ok("10 hovered tab: × doesn't overlap the title and the tab doesn't reflow", await ev((w) => {
  const t = document.querySelector('[data-dest="launch-board"]'), x = t.querySelector(".close").getBoundingClientRect(), s = t.querySelector(".tab-open span").getBoundingClientRect();
  return getComputedStyle(t.querySelector(".close")).visibility === "visible" && s.right <= x.left && t.getBoundingClientRect().width === w;
}, lbW));
const ft = await center('[data-dest="field-trip"] .tab-open');
await page.mouse.move(ft[0], ft[1]);
ok("10 truncated tab: × sits clear of the ellipsis", await ev(() => { const t = document.querySelector('[data-dest="field-trip"]'); return t.querySelector(".tab-open span").getBoundingClientRect().right <= t.querySelector(".close").getBoundingClientRect().left; }));

/* ===== 11. Stale .hovered, thread recompute ======================================================== */
await go();
ok("11 default state shows the resting-pointer stand-in", await ev(() => document.getElementById("offline-maps").classList.contains("hovered")));
await page.mouse.move(1100, 800);
ok("11 first real pointer event elsewhere clears it", await ev(() => !document.getElementById("offline-maps").classList.contains("hovered") && document.getElementById("threadline").hasAttribute("hidden")));
await go();
await page.keyboard.press("Tab");
ok("11 first real focus event clears it", await ev(() => !document.getElementById("offline-maps").classList.contains("hovered")));
for (const h of ["#switcher", "#palette", "#chat-split", "#account", "#focus-right", "#compose-menu", "#server-list", "#new-tab", "#single-pane", "#doc-left"]) {
  await go(h);
  ok(`11 ${h}: no stale .hovered`, await ev(() => !document.querySelector(".message.hovered")));
}
await go();
await page.focus(".page .anchor");
const before = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await page.waitForTimeout(150);
ok("11 thread recomputed after the directory collapses", await ev((b) => {
  const d = document.querySelector("#threadline path").getAttribute("d"), t = document.querySelector("#offline-maps .tick").getBoundingClientRect();
  const x = parseFloat(d.slice(1));
  return d !== b && Math.abs(x - (t.left + t.width / 2)) < 0.5 && !document.getElementById("threadline").hasAttribute("hidden");
}, before));

/* ===== 12–13. Cutouts, names, sizes ================================================================ */
await go();
const th = await center(".theo-tab .tab-open");
await page.mouse.move(th[0], th[1]);
ok("12 hovered non-current tab: cutout = surface-1", await ev(() => getComputedStyle(document.querySelector(".theo-tab .status")).borderColor === "rgb(30, 31, 34)"));
const ub = await center(".rail .user");
await page.mouse.move(ub[0], ub[1]);
ok("12 hovered rail avatar: cutout = surface-2", await ev(() => getComputedStyle(document.querySelector(".rail .user .status")).borderColor === "rgb(39, 40, 44)"));
ok("13 search input has an explicit name", (await page.getByRole("textbox", { name: "Search Ridgeline Studio", exact: true }).count()) === 1);
await page.keyboard.press("Control+k");
ok("13 palette combobox name excludes the shortcut hint", (await page.getByRole("combobox", { name: "Jump to a conversation, document or server", exact: true }).count()) === 1);
await page.keyboard.press("Escape");
ok("13 composer input hit height >= 24px", await ev(() => [...document.querySelectorAll(".compose input")].filter((i) => i.offsetParent).every((i) => i.getBoundingClientRect().height >= 24)));
await page.focus("#search");
const cp = await ev(() => { const c = document.querySelector(".pane:first-of-type .compose").getBoundingClientRect(); return [c.right - 6, c.top + 4]; });
await page.mouse.click(cp[0], cp[1]);
ok("13 clicking the composer's empty padding focuses its input", (await active()).id === "composer");
ok("13 --status-border listed in proposed tokens", /Proposed tokens:[\s\S]*status-border/.test(head));

/* ===== 14–15. Counts =============================================================================== */
for (const h of ["", "#chat-split"]) {
  await go(h);
  ok(`14 ${h || "default"}: palette For you sum = For you row = Chat rail`, await ev(() => {
    const sum = [...document.querySelectorAll('[aria-labelledby="g-you"] [role="option"]:not([hidden]) .badge')].reduce((n, b) => n + +b.textContent, 0);
    const row = +document.querySelector("#directory-1 .foryou-count").textContent, rail = +document.getElementById("chat-count").textContent;
    return sum === row && row === rail ? true : [sum, row, rail];
  }));
}
ok("14 review requests live in a GitHub group with the GitHub rail's number", await ev(() =>
  !document.querySelector('[aria-labelledby="g-you"] [data-feature="github"]') &&
  document.querySelector('[aria-labelledby="g-github"] .badge').textContent === document.querySelector('.rail [data-feature="github"] .badge').textContent));
await go();
ok("15 row visible: Theo's tab shows the pip, not the number", await ev(() => { const t = document.querySelector(".theo-tab"); return !t.querySelector(".pip").hidden && t.querySelector(".badge").hidden; }));
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
ok("15 directory collapsed: the tab shows the number", await ev(() => { const t = document.querySelector(".theo-tab"); return t.querySelector(".pip").hidden && !t.querySelector(".badge").hidden && t.querySelector(".badge").textContent === "1" && getComputedStyle(t.querySelector(".badge")).visibility === "visible"; }));

/* ===== 16 / H. Thread line ======================================================================== */
await go();
ok("16 anchor right: tick → bottom padding → content edge → cubic to the anchor's left edge", await ev(() => {
  const d = document.querySelector("#threadline path").getAttribute("d");
  const m = /^M([\d.]+) ([\d.]+)V([\d.]+)Q[\d. ]+H([\d.]+)C[\d. ]+ ([\d.]+) ([\d.]+)$/.exec(d);
  if (!m) return d;
  const row = document.getElementById("offline-maps").getBoundingClientRect(), a = document.querySelector(".page .anchor").getBoundingClientRect();
  const p = document.querySelector("#offline-maps p").getBoundingClientRect();
  const yb = +m[3] + 4;
  return yb > p.bottom && yb < row.bottom && Math.abs(+m[4] - (row.right - 24)) < 0.5 && Math.abs(+m[5] - a.left) < 0.5 && (a.left - +m[4]) >= 41 ? true : [d, a.left];
}));
ok("16 tick stays a ring, stroke thickens to 3px", await ev(() => { const s = getComputedStyle(document.querySelector("#offline-maps .tick")); return s.backgroundColor === "rgba(0, 0, 0, 0)" && s.borderTopWidth === "3px"; }));
ok("16 anchor ring in thread-ink while drawn", await ev(() => /169, 95, 55/.test(getComputedStyle(document.querySelector(".page .anchor")).boxShadow)));
ok("H clip = the two content viewports (message log, page viewport)", await ev(() => {
  const [r1, r2] = [...document.querySelectorAll("#thread-clip rect")].map((r) => ["x", "y", "width", "height"].map((k) => +r.getAttribute(k)));
  const log = document.querySelector(".pane:first-of-type .log").getBoundingClientRect(), ds = document.querySelector(".doc-scroll").getBoundingClientRect();
  const near = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 0.5);
  return near(r1, [log.left, log.top, log.width, log.height]) && near(r2, [ds.left, ds.top, ds.width, ds.height]) && document.querySelector("#threadline path").getAttribute("clip-path") === "url(#thread-clip)" ? true : [r1, r2];
}));
await go("#doc-left");
await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps p").getBoundingClientRect(); return [r.left + 40, r.top + 8]; })));
await settle();
ok("H #doc-left: document pane on the left, chat on the right", await ev(() => document.querySelector(".drive").getBoundingClientRect().right <= document.querySelector(".pane:first-of-type").getBoundingClientRect().left + 1));
ok("H #doc-left: anchor sits in the page's right margin (nearest the divider)", await ev(() => { const a = document.querySelector(".page .anchor").getBoundingClientRect(), p = document.querySelector(".page p").getBoundingClientRect(); return a.left >= p.right - 0.5; }));
// (the #doc-left connector checks are in section (c): the docked directory now hides the connector)
await go();
await fx.tallLog();
await settle();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top - 200; });
await page.focus(".page .anchor");
await settle();
const d1 = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
ok("H scrolled fixture: drawn while both ends are inside their viewports", await ev(() => !document.getElementById("threadline").hasAttribute("hidden")));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop += 40));
await settle();
ok("H scrolling the conversation recomputes the path (start follows the tick)", await ev((b) => { const d = document.querySelector("#threadline path").getAttribute("d"), t = document.querySelector("#offline-maps .tick").getBoundingClientRect(); return d !== b && Math.abs(parseFloat(d.split(" ")[1]) - t.bottom) < 0.5; }, d1));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop += 400));
await settle();
ok("H tick scrolled out of the message viewport: line hidden, ends unmarked", await ev(() => document.getElementById("threadline").hasAttribute("hidden") && !document.querySelector(".page .anchor").classList.contains("thread-on")));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop -= 400));
await settle();
ok("H scrolled back in: line returns", await ev(() => !document.getElementById("threadline").hasAttribute("hidden")));
await fx.tallPage();
await settle();
await ev(() => { const a = document.querySelector(".page .anchor"), v = document.querySelector(".doc-scroll"); v.scrollTop += a.getBoundingClientRect().top - v.getBoundingClientRect().top - 300; });
await settle();
const d2 = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
await ev(() => (document.querySelector(".doc-scroll").scrollTop += 60));
await settle();
ok("H scrolling the document recomputes the end (anchor's edge)", await ev((b) => { const d = document.querySelector("#threadline path").getAttribute("d"), a = document.querySelector(".page .anchor").getBoundingClientRect(); const end = d.trim().split(" ").slice(-2).map(Number); return d !== b && Math.abs(end[1] - (a.top + a.height / 2)) < 0.5; }, d2));
await ev(() => (document.querySelector(".doc-scroll").scrollTop -= 60));
await page.click(".pane:first-of-type .toggle-list");
await fx.narrow(760);
await settle();
await page.click(".pane:first-of-type .toggle-list");
await page.mouse.move(...(await center(".page .anchor"))); // focus would close the overlay (I-9); hover doesn't
await settle();
ok("H a covered end (directory overlay over the tick) hides the line", await ev(() => !document.getElementById("directory-1").hidden && document.getElementById("directory-1").classList.contains("overlay") && document.getElementById("threadline").hasAttribute("hidden")));
await ev(() => document.querySelector("main").style.removeProperty("--side-width"));
await page.keyboard.press("Escape");
await page.focus(".page .anchor");
await settle();
await ev(() => (document.querySelector(".doc-scroll").scrollTop += 800));
await settle();
ok("H anchor scrolled out of the page viewport: line hidden", await ev(() => document.getElementById("threadline").hasAttribute("hidden")));

/* ===== 17–19 and carried-over 01d checks ========================================================== */
await go();
ok("17 Meetings 'soon' in rail-text with 11:00 under it", await ev(() => { const b = document.querySelector('.rail [data-feature="meetings"]'); return getComputedStyle(b).color === "rgb(196, 196, 204)" && b.textContent.trim().startsWith("11:00"); }));
ok("17 Board glyph is three columns", await ev(() => document.querySelectorAll("#f-board path").length === 3));
ok("17 elsewhere is a ghost monogram chip (NB 2)", await ev(() => { const e = document.querySelector(".elsewhere"); return e.querySelector(".monogram.ghost").textContent === "NB" && e.querySelector(".badge").textContent === "2"; }));
ok("18 directory-2 lists the same rows as directory-1", await ev(() => {
  const rows = (id) => [...document.querySelectorAll(`#${id} .navrow[data-dest]`)].map((r) => r.dataset.dest).join(",");
  return rows("directory-1") === rows("directory-2") ? true : [rows("directory-1"), rows("directory-2")];
}));
ok("19 slip fold is 12×24", await ev(() => { const s = getComputedStyle(document.querySelector(".slip"), "::before"); return s.width === "12px" && s.height === "24px"; }));
await page.mouse.click(1100, 700);
ok("A1 click right pane moves focus set and rail", await ev(() => document.querySelector(".drive").classList.contains("focused") && document.querySelector('.rail [data-feature="drive"]').getAttribute("aria-current") === "page"));
await page.keyboard.press("F6");
ok("A1 F6 back to left", await ev(() => document.querySelector(".pane").classList.contains("focused")));
await page.keyboard.press("Control+Shift+F");
ok("A2 Ctrl+Shift+F focuses search", (await active()).id === "search");
await page.keyboard.press("Control+k");
ok("A2 main inert while palette open", await ev(() => document.querySelector("main").inert && document.querySelector("header").inert));
await page.keyboard.type("zzz");
ok("A2 no match hides every option and shows the empty message", await ev(() => [...document.querySelectorAll("[role=option]")].every((o) => getComputedStyle(o).display === "none") && !document.querySelector(".palette-empty").hidden));
await page.keyboard.press("Tab");
ok("A2 Tab stays in the dialog", (await active()).id === "palette-input");
await page.keyboard.press("Escape");
ok("A6 tooltips role+id+describedby", await ev(() => [...document.querySelectorAll(".tip")].every((t) => t.getAttribute("role") === "tooltip" && t.id && document.querySelector(`[aria-describedby="${t.id}"]`))));
await go("#chat-split");
ok("A10 split: Theo read → Chat 3, For you 3, row not bold, palette Theo gone", await ev(() => document.getElementById("chat-count").textContent === "3" && document.querySelector(".foryou-count").textContent === "3" && !document.getElementById("row-theo").classList.contains("unread") && document.querySelector(".theo-opt").hidden));
await go();
const an = await center(".page .anchor");
await page.mouse.move(an[0], an[1]);
ok("C20 anchor hover draws the thread and highlights the message", await ev(() => !document.getElementById("threadline").hasAttribute("hidden") && document.getElementById("offline-maps").classList.contains("linked-hot")));
const lab = await ev(() => { const r = document.querySelectorAll(".check")[1].getBoundingClientRect(); return [r.x + 200, r.y + r.height / 2]; });
await page.mouse.click(lab[0], lab[1]);
ok("A7 checklist label click toggles", await ev(() => document.querySelectorAll(".check")[1].getAttribute("aria-checked") === "true"));

/* ===== BRIEF numbers =============================================================================== */
const targets = async (label) => {
  const small = await ev(() => [...document.querySelectorAll("button, input, [role=checkbox], [role=option], [role=separator][tabindex], .divider, a")]
    .filter((el) => el.offsetParent !== null && getComputedStyle(el).visibility === "visible")
    .map((el) => { const r = el.getBoundingClientRect(); return { el: (el.getAttribute("aria-label") || el.className || el.textContent.trim()).slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) }; })
    .filter((x) => x.w < 24 || x.h < 24));
  ok(`A7 ${label}: every visible target >= 24px`, small.length === 0, small);
};
const typeStats = () => ev(() => {
  const sizes = new Set(), weights = new Set();
  for (const el of document.querySelectorAll("body *")) {
    if (!el.offsetParent && el.tagName !== "BODY") continue;
    if (![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
    const cs = getComputedStyle(el);
    sizes.add(cs.fontSize);
    weights.add(cs.fontWeight);
  }
  return { sizes: [...sizes].sort(), weights: [...weights].sort() };
});
const allowedSizes = new Set(["12px", "14px", "15px", "18px", "20px", "36px"]), allowedWeights = new Set(["400", "500", "600", "700"]);
for (const h of ["", "#chat-split", "#chat-split-list", "#server-list", "#single-pane", "#doc-left", "#new-tab", "#palette", "#account", "#switcher"]) {
  await go(h);
  await targets(h || "default");
  const t = await typeStats();
  ok(`BRIEF ${h || "default"}: rendered sizes ⊆ the 6 and weights ⊆ 400/500/600/700`, t.sizes.every((s) => allowedSizes.has(s)) && t.weights.every((w) => allowedWeights.has(w)), t);
}
await go();
await page.click(".pane:first-of-type .all-tabs");
await targets("All tabs menu open");
await page.keyboard.press("Escape");
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await targets("empty pane");
const t = await typeStats();
ok("BRIEF empty pane: sizes and weights in range", t.sizes.every((s) => allowedSizes.has(s)) && t.weights.every((w) => allowedWeights.has(w)), t);
const src = readFileSync(FILE, "utf8");
const css = src.slice(src.indexOf("<style>"), src.indexOf("</style>"));
const rootEnd = css.indexOf("}", css.indexOf(":root {"));
const hexOutsideRoot = (css.slice(0, css.indexOf(":root {")) + css.slice(rootEnd)).match(/#[0-9a-fA-F]{3,8}\b/g) || [];
ok("BRIEF no hex colours in CSS outside :root", hexOutsideRoot.length === 0, hexOutsideRoot);
const script = src.slice(src.indexOf("<script>"), src.indexOf("</script>"));
ok("BRIEF no hex colours in the script", !/#[0-9a-fA-F]{6}\b/.test(script.replace(/#i-|#f-/g, "")));
ok("BRIEF no browser-only effects (backdrop-filter, blend modes, filter, variable axes)", !/backdrop-filter|mix-blend-mode|background-blend-mode|(?<![.\w-])filter\s*:|font-variation-settings|font-weight:\s*\d*[1-9]\d?(?<!00);/.test(css));
const sizesInCss = new Set((css.match(/font-size:\s*([^;]+);/g) || []).map((s) => s.replace(/font-size:\s*|;/g, "")));
ok("BRIEF CSS font-size values are only the six tokens (or inherit)", [...sizesInCss].every((v) => /^var\(--(tiny|ui|copy|head|sub|title)\)$|^inherit$/.test(v)), [...sizesInCss]);
const weightsInCss = new Set((css.match(/font-weight:\s*([^;]+);/g) || []).map((s) => s.replace(/font-weight:\s*|;/g, "")));
ok("BRIEF CSS weights are static", [...weightsInCss].every((v) => /^(400|500|600|700)$/.test(v)), [...weightsInCss]);
ok("BRIEF no style= attributes in the source", !/\sstyle="/.test(src.slice(src.indexOf("<body"))));
const C = { text: "#f7f6f4", muted: "#b0b1bb", chat: "#222326", s1: "#1e1f22", s2: "#27282c", s3: "#34353b", bg: "#17181a", control: "#878791" };
const pairs = [["empty-state text (text-muted on chat)", C.muted, C.chat, 4.5], ["empty-state button (text on surface-3)", C.text, C.s3, 4.5], ["empty-state kbd (text-muted on surface-3)", C.muted, C.s3, 4.5], ["All tabs item (text on surface-2)", C.text, C.s2, 4.5], ["All tabs hover (text on surface-3)", C.text, C.s3, 4.5], ["strip icons (text-muted on surface-3)", C.muted, C.s3, 3], ["scrollbar thumb (control on chat)", C.control, C.chat, 3],
  ["find match (text on surface-3)", C.text, C.s3, 4.5], ["find match on paper (ink on shade)", "#23292d", "#eae7de", 4.5], ["find count (text-muted on surface-1)", C.muted, C.s1, 4.5],
  ["find field placeholder (text-muted on bg)", C.muted, C.bg, 4.5], ["toast (text on surface-3)", C.text, C.s3, 4.5], ["toast border (control on chat)", C.control, C.chat, 3],
  ["current-match underline (text on surface-3)", C.text, C.s3, 3], ["current-match underline on paper (ink on shade)", "#23292d", "#eae7de", 3],
  ["loading line (text-muted on chat)", C.muted, C.chat, 4.5], ["split tooltip kbd (text-muted on surface-3)", C.muted, C.s3, 4.5]];
for (const [n, f, b, min] of pairs) ok(`BRIEF contrast ${n} = ${cr(f, b)} ≥ ${min}`, cr(f, b) >= min);

/* ===================================================================================================
   01g: council decisions (a)–(d) and findings 1–8
   =================================================================================================== */
const sendOn = (sel) => ev((s) => !document.querySelector(s).closest(".compose").querySelector('[aria-label="Send"]').disabled, sel);
const inputValue = (sel) => ev((s) => document.querySelector(s).value, sel);
const toastText = () => ev(() => { const t = document.getElementById("toast"); return t.hidden ? null : t.textContent.trim(); });
const pressedOf = (id) => ev((i) => document.getElementById(i).getAttribute("aria-pressed"), id);
const clearAnnounce = () => ev(() => (document.getElementById("announce").textContent = ""));
const widthOf = (sel) => ev((s) => document.querySelector(s).getBoundingClientRect().width, sel);
const findState = (sel) => ev((s) => {
  const p = document.querySelector(s), bar = p.querySelector(".findbar");
  return bar && !bar.hidden ? { count: bar.querySelector(".find-count").textContent, hits: p.querySelectorAll(".find-hit").length, cur: [...p.querySelectorAll(".find-hit")].findIndex((h) => h.classList.contains("current")), focus: document.activeElement === bar.querySelector("input") } : null;
}, sel);

/* ===== (a) Mod+\ = Show in the other pane ========================================================== */
await go();
await page.focus("#composer");
let d0 = await tabCount(".drive");
await page.keyboard.press("Control+Backslash");
ok("a Mod+\\ shows design-review in the other pane (new tab there), focus follows, the original stays", await ev(() =>
  document.querySelector(".drive .tab.current").dataset.dest === "design-review" && document.querySelector(".drive").classList.contains("focused") &&
  document.activeElement.closest(".drive") !== null && !!document.querySelector('.pane:first-of-type .tab[data-dest="design-review"]')) && (await tabCount(".drive")) === d0 + 1);
await page.keyboard.press("F6");
await page.keyboard.press("Control+Backslash");
ok("a Mod+\\ again reuses the matching tab in the other pane, adds none", (await tabCount(".drive")) === d0 + 1 && (await curDest(".drive")) === "design-review");
await go("#focus-right");
await page.keyboard.press("Control+Backslash");
ok("a from the right pane: Q3 roadmap shows in the left pane, which becomes focused", (await curDest()) === "q3" && (await ev(() => document.querySelector(".pane:first-of-type").classList.contains("focused") && document.querySelectorAll('.drive .tab[data-dest="q3"]').length === 1)));
await go();
await page.click(".drive .split-btn");
ok("a the right strip's button is Mod+\\ for its own pane", (await curDest()) === "q3" && (await ev(() => document.querySelector(".pane:first-of-type").classList.contains("focused"))));
await go();
ok("a every strip's button is named 'Show in the other pane' and advertises Mod+\\", await ev(() => [...document.querySelectorAll(".split-btn")].every((b) => b.getAttribute("aria-label") === "Show in the other pane" && b.getAttribute("aria-keyshortcuts") === "Control+\\" && b.querySelector(".tip kbd").textContent === "Ctrl+\\")));
await go("#single-pane");
await page.focus("#composer");
await page.keyboard.press("Control+Backslash");
ok("a single pane: Mod+\\ splits right; the new chat pane draws design-review, the left keeps its 4 tabs", await ev(() => {
  const c = document.querySelector(".chat2");
  return c.offsetParent !== null && c.classList.contains("focused") && c.querySelector(".conversation h1").textContent === "design-review" &&
    document.getElementById("composer-theo").getAttribute("aria-label") === "Message #design-review" && c.querySelectorAll(".tab").length === 1 &&
    document.querySelectorAll(".pane:first-of-type .tab").length === 4 && document.activeElement.id === "composer-theo" && !document.body.classList.contains("single");
}));

/* ===== (b) Mute and Deafen are global call-safety keys ============================================= */
await go();
await page.click(".server");
await page.keyboard.press("Control+Shift+m");
ok("b Mod+Shift+M inside an open menu mutes; the menu stays open and focus stays on its item", (await pressedOf("mute")) === "true" && (await ev(() => !document.getElementById("switcher").hidden && !!document.activeElement.closest("#switcher"))));
ok("b each press shows the toast and announces it", (await toastText()) === "Microphone muted" && (await announced()) === "Microphone muted");
await page.keyboard.press("Escape");
await page.keyboard.press("Control+k");
await page.keyboard.press("Control+Shift+d");
ok("b Mod+Shift+D with the palette open: deafened, palette open, focus in the field", (await pressedOf("deafen")) === "true" && (await paletteOpen()) && (await active()).id === "palette-input" && (await toastText()) === "Deafened");
ok("b the toast is drawn above the palette's scrim", await ev(() => { const r = document.getElementById("toast").getBoundingClientRect(); const e = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!e && !!e.closest("#toast"); }));
ok("b …and nothing behind the palette was marked read (Chat stays 4)", await ev(() => document.getElementById("chat-count").textContent === "4"));
await page.keyboard.press("Escape");
await go("#chat-split-list");
await page.keyboard.press("Control+Shift+m");
ok("b in the directory overlay: muted, overlay still open, focus still in its filter", (await pressedOf("mute")) === "true" && (await ev(() => !document.getElementById("directory-2").hidden && !!document.activeElement.closest("#directory-2"))));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await page.keyboard.press("Control+Shift+m");
ok("b in an empty pane: muted, the empty state keeps focus", (await pressedOf("mute")) === "true" && (await ev(() => document.activeElement === document.querySelector(".pane-empty button"))));
await go();
await page.focus("#composer");
await fire({ key: "M", code: "KeyM", ctrlKey: true, shiftKey: true, isComposing: true });
ok("b IME composition wins over the call keys", (await pressedOf("mute")) === "false" && (await toastText()) === null);
await page.click(".rail .leave-call");
await clearAnnounce();
await page.focus("#composer");
await page.keyboard.press("Control+Shift+m");
ok("b outside a call the keys are unbound: no toggle, no toast, no announcement", (await pressedOf("mute")) === "false" && (await toastText()) === null && (await announced()) === "" && (await ev(() => document.querySelector(".callbar").offsetParent === null)));

/* ===== (c) The connector needs adjacent viewports ================================================== */
const hoverLinked = async () => {
  await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps p").getBoundingClientRect(); return [r.left + 40, r.top + 8]; })));
  await settle();
};
const threadState = () => ev(() => ({ line: !document.getElementById("threadline").hasAttribute("hidden"), tick: getComputedStyle(document.querySelector("#offline-maps .tick")).borderTopWidth, anchor: document.querySelector(".page .anchor").classList.contains("thread-on") }));
await go("#doc-left");
await hoverLinked();
let ts = await threadState();
ok("c #doc-left: the docked directory sits between the viewports, so no connector; both ends stay emphasized", !ts.line && ts.tick === "3px" && ts.anchor, ts);
await shot("doc-left.png");
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await hoverLinked();
ts = await threadState();
ok("c directory collapsed: the viewports are adjacent and the connector draws", ts.line && ts.tick === "3px" && ts.anchor, ts);
ok("H #doc-left: line leaves through the gutter to the row's start, cubic to the anchor's right edge", await ev(() => {
  const d = document.querySelector("#threadline path").getAttribute("d");
  const m = /^M([\d.]+) ([\d.]+)H([\d.]+)C[\d. ]+ ([\d.]+) ([\d.]+)$/.exec(d);
  if (!m || document.getElementById("threadline").hasAttribute("hidden")) return d;
  const t = document.querySelector("#offline-maps .tick").getBoundingClientRect(), row = document.getElementById("offline-maps").getBoundingClientRect(), a = document.querySelector(".page .anchor").getBoundingClientRect();
  return Math.abs(+m[1] - t.left) < 0.5 && Math.abs(+m[3] - row.left) < 0.5 && Math.abs(+m[4] - a.right) < 0.5 && Math.abs(+m[5] - (a.top + a.height / 2)) < 0.5 ? true : [d, t.left, row.left, a.right];
}));
ok("H #doc-left: the gutter segment crosses no text (time is right of the tick)", await ev(() => { const t = document.querySelector("#offline-maps .tick").getBoundingClientRect(), time = document.querySelector("#offline-maps time").getBoundingClientRect(); return time.left >= t.right; }));
await shot("fixture-doc-left-connected.png");
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await hoverLinked();
ts = await threadState();
ok("c directory opened again: the connector is hidden again (recomputed on directory change)", !ts.line && ts.anchor, ts);
await go("#doc-left");
await fx.narrow(900);
await settle();
await hoverLinked();
ts = await threadState();
ok("c resize: the chat pane narrows under 520px, its directory collapses (I-9) and the connector draws", ts.line && (await ev(() => document.getElementById("directory-1").hidden)), ts);
await go();
await hoverLinked();
ok("c default split: the viewports are adjacent (only the pane border between them)", (await threadState()).line);

/* ===== (d) Shortcut registry, rebinding, layouts, reachability ===================================== */
await go();
ok("d rebind() accepts a free binding", await ev(() => rebind("search", ["Mod+Shift+J"])));
ok("d every label follows the registry: field, its kbd, the palette hint", await ev(() => document.getElementById("search").getAttribute("aria-keyshortcuts") === "Control+Shift+J" && document.querySelector(".search kbd").textContent === "Ctrl+Shift+J" && document.querySelector(".palette-field .hint kbd").textContent === "Ctrl+Shift+J"));
await page.focus("#composer");
await page.keyboard.press("Control+Shift+f");
ok("d …and dispatch follows it: the old key no longer searches", (await active()).id === "composer");
await page.keyboard.press("Control+Shift+j");
ok("d …the new one does", (await active()).id === "search");
await clearAnnounce();
ok("d a binding another command uses is refused, and the conflict is named", (await ev(() => rebind("find", ["Mod+K"]))) === false && /already used by palette/.test(await announced()));
await go("", "?win");
await page.focus("#composer");
await page.keyboard.press("Control+e");
ok("d Windows: Ctrl+E is a search alias", (await active()).id === "search");
await go("", "?linux");
await page.focus("#composer");
await page.keyboard.press("Control+e");
ok("d Linux: Ctrl+E is not a default (the search alias is Windows-only)", (await active()).id === "composer");
for (const [lay, ch, comma] of [["de", "#", ","], ["fr", "*", ";"]]) {
  await go("", `?win&layout=${lay}`);
  ok(`d ${lay}: Mod+\\ is labelled with the layout's character (Ctrl+${ch}), Settings with Ctrl+${comma}`, await ev(([c, k]) => document.querySelector(".split-btn .tip kbd").textContent === `Ctrl+${c}` && document.querySelector(".split-btn").getAttribute("aria-keyshortcuts") === `Control+${c}` && document.querySelector("#account [data-cmd=settings] kbd").textContent === `Ctrl+${k}`, [ch, comma]));
  await page.focus("#composer");
  await page.keyboard.press("Control+Backslash");
  ok(`d ${lay}: dispatch still matches the physical key`, (await curDest(".drive")) === "design-review");
}
// Final fixes, item 1: reserved chords are compared by what the layout produces. On Linux, AZERTY's Comma
// key types ";", so Settings' Ctrl+, would be Ctrl+; (IBus emoji, Fcitx clipboard): it is dropped there.
await go("", "?linux&layout=fr");
ok("d Linux + AZERTY: Settings lands on reserved Ctrl+; and shows no shortcut", await ev(() => {
  const b = document.querySelector("#account [data-cmd=settings]");
  return b.querySelector("kbd").hidden && !b.hasAttribute("aria-keyshortcuts") && KEYS.settings.length === 0;
}));
ok("d Linux + AZERTY: Ctrl+\\ is unaffected (Ctrl+*)", await ev(() => document.querySelector(".split-btn .tip kbd").textContent === "Ctrl+*"));
await go("", "?linux");
await clearAnnounce();
ok("d rebind refuses a never-bound chord", (await ev(() => rebind("search", ["Mod+Shift+U"]))) === false && /reserved/.test(await announced()));
ok("d rebind refuses Shift alone on a text key", (await ev(() => rebind("mute", ["Shift+M"]))) === false);
ok("d rebind refuses no modifier", (await ev(() => rebind("mute", ["M"]))) === false);
ok("d rebind refuses an editor-local conflict, naming it", (await ev(() => rebind("search", ["Mod+B"]))) === false && /already used by bold/.test(await announced()));
// Item 2: zoom matching.
const zoom = (spec, init) => ev(([s, i]) => !!match(new KeyboardEvent("keydown", i), s), [spec, init]);
ok("d zoom in: Ctrl+= and Ctrl+Shift+= (the Shift + needs is ignored), numpad +", (await zoom("Mod+Plus", { key: "=", code: "Equal", ctrlKey: true })) && (await zoom("Mod+Plus", { key: "+", code: "Equal", ctrlKey: true, shiftKey: true })) && (await zoom("Mod+Plus", { key: "+", code: "NumpadAdd", ctrlKey: true })));
ok("d zoom in: any other extra modifier still refuses", !(await zoom("Mod+Plus", { key: "+", code: "Equal", ctrlKey: true, altKey: true })));
ok("d zoom out: physical Minus and numpad −, never AZERTY's '-' on Digit6", (await zoom("Mod+Minus", { key: ")", code: "Minus", ctrlKey: true })) && (await zoom("Mod+Minus", { key: "-", code: "NumpadSubtract", ctrlKey: true })) && !(await zoom("Mod+Minus", { key: "-", code: "Digit6", ctrlKey: true })));
ok("d reset: Digit0 and numpad 0; tab digits stay top-row only", (await zoom("Mod+0", { key: "0", code: "Numpad0", ctrlKey: true })) && !(await zoom("Alt+#", { key: "1", code: "Numpad1", altKey: true })));
await go("", "?mac&layout=de");
ok("d mac + QWERTZ: ⌘# on the split button", await ev(() => document.querySelector(".split-btn .tip kbd").textContent === "⌘#"));
await go();
await page.keyboard.press("Control+k");
ok("d the palette's Commands stay out of the default list", await ev(() => document.querySelector('[aria-labelledby="g-commands"]').hidden));
await page.keyboard.type("search");
ok("d typing 'search' lists Search messages with its key", await ev(() => !document.getElementById("opt-14").hidden && document.getElementById("opt-14").querySelector("kbd").textContent === "Ctrl+Shift+F"));
await page.keyboard.press("Enter");
ok("d …and Enter focuses the search field", !(await paletteOpen()) && (await active()).id === "search");
await page.focus("#composer");
await page.keyboard.press("Control+k");
await page.keyboard.type("insert link");
await page.keyboard.press("Enter");
ok("d Insert link from the palette acts on the composer it returns to", !(await paletteOpen()) && (await active()).id === "composer" && /Insert link/.test(await announced()));
await clearAnnounce();
await page.click('.tools [aria-label="Insert link"]');
ok("d the document toolbar's link button works by click", /Insert link on the selection/.test(await announced()));
await page.keyboard.press("Control+t");
await page.keyboard.type("link");
ok("d New tab mode never lists Commands", await ev(() => document.getElementById("opt-15").hidden));
await page.keyboard.press("Escape");

/* ===== 13. Owner decision (16 December 2026): Next tab and Previous tab are palette Commands ======== */
const paletteRun = async (query) => {
  await page.keyboard.press("Control+k");
  await page.keyboard.type(query);
  const sel = await ev(() => document.querySelector('.palette [role="option"][aria-selected="true"]')?.id);
  await page.keyboard.press("Enter");
  return sel;
};
await go();
await page.keyboard.press("Control+k");
ok("owner 13 the palette's default list hides Next tab and Previous tab", await ev(() => document.getElementById("opt-16").hidden && document.getElementById("opt-17").hidden));
await page.keyboard.type("tab");
ok("owner 13 typing 'tab' lists both under Commands with their registry keys", await ev(() => { const n = document.getElementById("opt-16"), p = document.getElementById("opt-17"); return !n.hidden && !p.hidden && n.closest('[role="group"]').getAttribute("aria-labelledby") === "g-commands" && n.querySelector("kbd").textContent === "Ctrl+Tab" && p.querySelector("kbd").textContent === "Ctrl+Shift+Tab"; }));
await page.keyboard.press("Escape");
await page.focus("#composer");
ok("owner 13 Next tab from the content selects the next tab", (await paletteRun("next tab")) === "opt-16" && !(await paletteOpen()) && (await curDest()) === "launch-board");
ok("owner 13 …and focus lands on a visible element", await ev(() => document.activeElement !== document.body && document.activeElement.offsetParent !== null));
await page.focus("#composer");
ok("owner 13 Previous tab steps back", (await paletteRun("previous tab")) === "opt-17" && (await curDest()) === "design-review");
await page.focus("#composer");
await paletteRun("previous tab");
ok("owner 13 Previous tab wraps from the first tab to the last logical tab", (await curDest()) === "field-trip");
await go();
await page.focus('.pane:first-of-type .theo-tab .tab-open');
await paletteRun("next tab");
ok("owner 13 from a focused tab button it counts from that button and keeps focus on the strip", await ev(() => document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "field-trip" && !!document.activeElement.closest(".pane:first-of-type .tabs")));
ok("owner 13 the labels follow a rebind", (await ev(() => rebind("nextTab", ["Ctrl+PageDown"]))) === true && (await ev(() => document.getElementById("opt-16").querySelector("kbd").textContent)) === "Ctrl+PgDn");
await page.keyboard.press("Control+t");
await page.keyboard.type("tab");
ok("owner 13 New tab mode never lists Next tab or Previous tab", await ev(() => document.getElementById("opt-16").hidden && document.getElementById("opt-17").hidden));
await page.keyboard.press("Escape");
await go("", "?mac");
ok("owner 13 mac: the labels read ⌃Tab and ⌃⇧Tab", await ev(() => document.getElementById("opt-16").querySelector("kbd").textContent === "⌃Tab" && document.getElementById("opt-17").querySelector("kbd").textContent === "⌃⇧Tab"));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await paletteRun("next tab");
ok("owner 13 in an empty pane Next tab does nothing and focus returns to the Open button", await ev(() => document.querySelector(".pane").classList.contains("empty") && document.getElementById("palette-scrim").hidden && document.activeElement === document.querySelector(".pane-empty button")));

/* ===== 1. Drafts belong to the conversation ======================================================== */
await go();
await page.focus("#composer");
await page.keyboard.type("The legend needs a scale bar");
ok("1 typing a draft enables Send", await sendOn("#composer"));
await page.keyboard.press("Control+k");
await page.keyboard.type("engineering");
await page.keyboard.press("Enter");
ok("1 in place to #engineering: the draft stays with design-review; empty composer, Send disabled", (await inputValue("#composer")) === "" && !(await sendOn("#composer")) && (await curDest()) === "engineering");
await page.keyboard.type("Ship the tile cache");
await page.keyboard.press("Alt+ArrowLeft");
ok("1 Back to design-review restores its draft, and Send is enabled with it", (await inputValue("#composer")) === "The legend needs a scale bar" && (await sendOn("#composer")));
await page.click('#directory-1 [data-dest="engineering"]');
ok("1 a directory click to #engineering restores that conversation's own draft", (await inputValue("#composer")) === "Ship the tile cache" && (await sendOn("#composer")));
await go("#chat-split");
await page.focus("#composer-theo");
await page.keyboard.type("Tile pack at 60 MB?");
await page.click('#directory-1 [data-dest="theo"]');
ok("1 a second tab of Theo's DM shows the same draft (shared, like read state)", (await inputValue("#composer")) === "Tile pack at 60 MB?" && (await sendOn("#composer")) && (await active()).id === "composer");
await page.keyboard.type("!");
ok("1 typing in one tab's composer updates the other tab's (one draft)", (await inputValue("#composer-theo")) === "Tile pack at 60 MB?!" && (await sendOn("#composer-theo")));
const backL = await ev(() => !document.querySelector('header [aria-label="Back"]').disabled);
await page.keyboard.press("F6");
const backR = await ev(() => !document.querySelector('header [aria-label="Back"]').disabled);
ok("1 history stays per tab: the left tab has a back stack, the right tab doesn't", backL && !backR, [backL, backR]);

/* ===== 2. Exact modifier sets in the palette and menus ============================================ */
await go();
let nL = await tabCount(".pane:first-of-type");
d0 = await tabCount(".drive");
await page.keyboard.press("Control+k");
await page.keyboard.type("general");
const sel0 = await ev(() => document.getElementById("palette-input").getAttribute("aria-activedescendant"));
for (const k of ["Alt+Enter", "Control+Alt+Enter", "Alt+ArrowDown", "Control+ArrowDown", "Shift+Escape", "Control+Escape"]) {
  await page.keyboard.press(k);
  ok(`2 ${k} in the palette does nothing (open, selection kept, no tab)`, (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL && (await tabCount(".drive")) === d0 && (await curDest()) === "design-review" && (await ev(() => document.getElementById("palette-input").getAttribute("aria-activedescendant"))) === sel0);
}
await page.keyboard.press("Control+Shift+Enter");
ok("2 Mod+Shift+Enter: a new tab in the other pane, focused", !(await paletteOpen()) && (await tabCount(".drive")) === d0 + 1 && (await curDest(".drive")) === "general" && (await ev(() => document.querySelector(".drive").classList.contains("focused"))));
await page.keyboard.press("Control+Shift+k");
await page.keyboard.type("q3");
await page.keyboard.press("Control+Shift+Enter");
ok("2 Mod+Shift+Enter never reuses: from the right pane, a new Q3 roadmap tab opens in the left one", (await ev(() => document.querySelectorAll('.pane:not(.closed) .tab[data-dest="q3"]').length === 2 && document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "q3")));
await go();
nL = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.click("#opt-10", { modifiers: ["Control"] });
ok("2 Ctrl-click on an option opens a new tab (Launch board is already open)", (await tabCount(".pane:first-of-type")) === nL + 1 && (await ev(() => document.querySelectorAll('.pane:first-of-type .tab[data-dest="launch-board"]').length)) === 2);
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.click("#opt-10", { modifiers: ["Alt"] });
ok("2 Alt-click on an option does nothing", await paletteOpen());
await page.keyboard.press("Escape");
await go("", "?mac");
nL = await tabCount(".pane:first-of-type");
await page.keyboard.press("Meta+k");
await page.keyboard.type("general");
await page.keyboard.press("Control+Enter");
ok("2 mac: ⌃↩ does nothing", (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL);
await page.click("#opt-5", { modifiers: ["Control"] });
ok("2 mac: ⌃-click (a secondary click) does nothing", (await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL);
await page.click("#opt-5", { modifiers: ["Meta"] });
ok("2 mac: ⌘-click opens a new tab", !(await paletteOpen()) && (await tabCount(".pane:first-of-type")) === nL + 1);
await go();
await page.click(".rail .user");
const on0 = (await active()).text;
for (const k of ["Alt+ArrowDown", "Control+ArrowDown", "Control+End", "Control+Enter", "Shift+Escape"]) {
  await page.keyboard.press(k);
  ok(`2 ${k} in a menu does nothing`, (await ev(() => !document.getElementById("account").hidden)) && (await active()).text === on0);
}
await page.keyboard.press("ArrowDown");
ok("2 plain ↓ still moves", /^Away/.test((await active()).text));
await page.keyboard.press("Escape");
await page.click(".rail .user");
await page.keyboard.type("set a", { delay: 40 });
ok("8 I-4 type-ahead: Space inside a live prefix is part of it ('set a' → Set a status message), the menu stays open", /^Set a status message/.test((await active()).text) && (await ev(() => !document.getElementById("account").hidden)));

/* ===== 3. Palette dismissal: press and release both on the scrim =================================== */
await go("#palette");
await page.keyboard.type("field trip");
const pf = await center("#palette-input");
await page.mouse.move(pf[0] + 60, pf[1]);
await page.mouse.down();
await page.mouse.move(700, 860, { steps: 6 });
await page.mouse.up();
ok("3 a drag that starts in the field and ends on the scrim never closes the palette", await paletteOpen());
const opt = await center("#opt-9");
await page.mouse.move(700, 860);
await page.mouse.down();
await page.mouse.move(opt[0], opt[1], { steps: 6 });
await page.mouse.up();
ok("3 a press on the scrim released over the dialog doesn't close it either", await paletteOpen());
await page.mouse.click(700, 860);
ok("3 a press and release both on the scrim closes it", !(await paletteOpen()));

/* ===== 4. I-10 geometry ============================================================================ */
const MIRA = '.pane:first-of-type .message[aria-label^="Mira"]';
await go();
await fx.tallLog();
await settle();
await ev((s) => { const row = document.querySelector(s), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top + 12; }, MIRA);
await settle();
await page.mouse.move(...(await ev((s) => { const r = document.querySelector(`${s} .slip`).getBoundingClientRect(); return [r.left + 20, r.top + 10]; }, MIRA)));
await settle();
ok("4 head row with its name line scrolled out: the strip flips below its last line, inside the viewport", await ev((s) => {
  const row = document.querySelector(s), st = row.querySelector(".actions").getBoundingClientRect(), log = row.closest(".log").getBoundingClientRect();
  const last = row.querySelector(".replies").getBoundingClientRect();
  return row.classList.contains("strip-below") && st.top >= last.bottom - 0.5 && st.top >= log.top && st.bottom <= log.bottom + 0.5 ? true : [row.className, st.top, last.bottom, log.bottom];
}, MIRA));
ok("4 …and clears every text of its row", (await stripClear(MIRA, 0)) === true);
await go();
await fx.tallLog();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.style.flex = "none"; log.style.height = `${row.offsetHeight + 28}px`; });
await settle();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top - 16; });
await settle();
await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps .gutter").getBoundingClientRect(); return [r.left + 4, r.top + r.height / 2]; })));
await settle();
ok("4 neither above nor below fits: the strip sticks to the viewport's top-right corner (the one allowed overlap)", await ev(() => {
  const row = document.getElementById("offline-maps"), st = row.querySelector(".actions").getBoundingClientRect(), log = row.closest(".log").getBoundingClientRect();
  return row.classList.contains("strip-stick") && !row.classList.contains("lane") && Math.abs(st.top - log.top) < 0.5 && Math.abs(st.right - row.getBoundingClientRect().right) < 0.5 ? true : [row.className, st.top, log.top];
}));
const TALL = '.pane:first-of-type .message[aria-label^="Theo Park, 10:24"]';
await go();
await ev(([s, long]) => (document.querySelector(`${s} p`).textContent = Array(16).fill(long).join(" ")), [TALL, LONG]);
await settle();
ok("4 a message taller than the viewport gets a lane (decided by layout, before any hover)", await ev((s) => document.querySelector(s).classList.contains("lane"), TALL));
await ev((s) => { const row = document.querySelector(s), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top + 160; }, TALL);
await settle();
await page.mouse.move(...(await ev(() => { const r = document.querySelector(".pane:first-of-type .log").getBoundingClientRect(); return [r.left + 200, r.top + r.height / 2]; })));
await settle();
ok("4 lane: the strip follows the viewport's top edge inside the lane", await ev((s) => { const row = document.querySelector(s), st = row.querySelector(".actions").getBoundingClientRect(), log = row.closest(".log").getBoundingClientRect(); return getComputedStyle(row.querySelector(".actions")).visibility === "visible" && Math.abs(st.top - log.top) < 0.5 ? true : [st.top, log.top]; }, TALL));
ok("4 lane: the strip never covers its row's text", (await stripClear(TALL, 0)) === true);
await shot("fixture-lane.png");
await go();
await ev(() => document.getElementById("offline-maps").before(document.querySelector(".pane:first-of-type .log .new")));
await settle();
ok("4 a separator ends a group: the grouped line after New renders as a head row (avatar and name)", await ev(() => { const r = document.getElementById("offline-maps"); return !r.classList.contains("cont") && r.querySelector(".body h2")?.textContent === "Theo Park" && !!r.querySelector(":scope > .person") && r.previousElementSibling.classList.contains("new"); }));
await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps p").getBoundingClientRect(); return [r.left + 20, r.top + 8]; })));
await settle();
ok("4 …and its strip docks as a head row's does, clear of its text", (await ev(() => { const row = document.getElementById("offline-maps"); return row.querySelector(".actions").getBoundingClientRect().top === row.getBoundingClientRect().top; })) && (await stripClear("#offline-maps", 0)) === true);

/* ===== 5. Pane lifecycle (I-14) ==================================================================== */
await go("#chat-split");
await page.focus("#composer-theo");
for (let i = 0; i < 3; i++) await page.click(".chat2 .tab.current .close");
ok("5 closing every tab of the right pane clears the split: one pane, no split state", await ev(() => !document.body.classList.contains("split") && document.body.classList.contains("single") && document.querySelector(".chat2").offsetParent === null && document.querySelector(".pane:first-of-type").getBoundingClientRect().width > 1300));
await page.click(".pane:first-of-type .all-tabs");
ok("5 …All tabs lists every logical tab of the remaining pane, and every tab is drawn or folded", await ev(() => {
  const tabs = [...document.querySelectorAll(".pane:first-of-type .tab")];
  return document.querySelectorAll("#all-tabs [role=menuitemradio]").length === tabs.length && tabs.every((t) => t.offsetParent !== null || t.classList.contains("folded"));
}));
await page.keyboard.press("Escape");
await page.keyboard.press("Alt+9");
ok("5 …and Alt+9 selects its last tab", await ev(() => document.querySelector(".pane:first-of-type .tab.current") === [...document.querySelectorAll(".pane:first-of-type .tab")].at(-1)));
await go("#single-pane");
await page.keyboard.press("Control+k");
await page.keyboard.type("nina");
await page.keyboard.press("Shift+Enter");
ok("5 single pane: Shift+Enter on Nina opens a new chat pane whose content is Nina's DM", await ev(() => {
  const c = document.querySelector(".chat2");
  return c.offsetParent !== null && document.querySelector(".drive").offsetParent === null && c.querySelectorAll(".tab").length === 1 && c.querySelector(".tab.current").dataset.dest === "nina" &&
    c.querySelector(".conversation h1").textContent === "Nina Vale" && document.getElementById("composer-theo").getAttribute("aria-label") === "Message Nina Vale" && document.activeElement.id === "composer-theo";
}));
ok("5 …the Drive pane wasn't reused and keeps its tabs", (await ev(() => document.querySelectorAll(".drive .tab").length)) === 2);
await go("#single-pane");
await page.keyboard.press("Control+k");
await page.keyboard.type("launch");
await page.keyboard.press("Shift+Enter");
ok("5 a destination this mockup doesn't draw opens in the loading state; focus waits on its tab button", await ev(() => {
  const p = [...document.querySelectorAll(".pane")].find((x) => x.offsetParent && x.classList.contains("loading"));
  return !!p && p.querySelector(".loading-line").textContent === "Opening Launch board…" && document.activeElement === p.querySelector(".tab.current .tab-open") && p.querySelectorAll(".tab").length === 1;
}));
await shot("fixture-loading.png");
await ev(() => (location.hash = "#focus-right"));
await settle();
ok("5 …and the pane it reused gets its own tabs back (set aside, not deleted)", (await ev(() => document.querySelectorAll(".drive .tab").length)) === 2 && (await ev(() => !document.querySelector(".drive").classList.contains("loading"))));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await page.keyboard.press("Control+k");
await page.keyboard.type("general");
await page.keyboard.press("Shift+Enter");
ok("5 an empty origin pane is reused: Shift+Enter fills it instead of splitting", await ev(() => document.body.classList.contains("single") && !document.querySelector(".pane").classList.contains("empty") && document.querySelector(".pane .tab.current").dataset.dest === "general" && document.activeElement.id === "composer"));
await go();
await page.focus('.pane:first-of-type .tab[data-dest="launch-board"] .tab-open');
await page.keyboard.press("Control+w");
ok("5 Mod+W with a non-current tab's button focused closes that tab; the selection stays; focus takes its place", await ev(() => !document.querySelector('.pane:first-of-type [data-dest="launch-board"]') && document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "design-review" && document.activeElement === document.querySelector(".theo-tab .tab-open")));
await page.keyboard.press("Control+w");
ok("5 …so repeated Mod+W keeps closing the focused tab", await ev(() => !document.querySelector(".pane:first-of-type .theo-tab") && document.querySelector(".pane:first-of-type .tab.current").dataset.dest === "design-review"));
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await clearAnnounce();
for (const k of ["Control+Backslash", "F6", "Control+w"]) await page.keyboard.press(k);
ok("5 empty single pane: Mod+\\, F6 and Mod+W do nothing", await ev(() => document.body.classList.contains("single") && document.querySelector(".pane").classList.contains("empty") && document.activeElement === document.querySelector(".pane-empty button") && document.getElementById("announce").textContent === "" && document.querySelector(".pane .split-btn").disabled));
await go("#single-pane", "?mac");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Meta+w");
await page.keyboard.press("Meta+w");
ok("5 mac: ⌘W with nothing open in the window is File ▸ Close Window", /Close Window/.test(await announced()));
await go();
await page.focus("#composer");
await page.keyboard.press("Control+k");
await page.keyboard.type("q3");
await page.keyboard.press("Enter");
ok("5 Jump Enter that reuses a tab in the other pane moves focus there", await ev(() => document.querySelector(".drive").classList.contains("focused") && document.activeElement.classList.contains("page")));
await go();
nL = await tabCount(".pane:first-of-type");
await page.keyboard.press("Control+k");
await page.keyboard.type("lau");
await page.keyboard.press("Control+t");
ok("5 Mod+T inside Jump switches to New tab, keeping the query", (await paletteOpen()) && (await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Open in new tab" && document.getElementById("palette-input").value === "lau" && document.querySelector('[aria-labelledby="g-servers"]').hidden)));
await page.keyboard.press("Control+k");
ok("5 Mod+K switches back to Jump", await ev(() => document.querySelector(".palette").getAttribute("aria-label") === "Jump to" && document.getElementById("palette-input").value === "lau"));
await page.keyboard.press("Control+t");
await page.keyboard.press("Enter");
ok("5 …and Enter in New tab mode adds a tab though Launch board is open", (await tabCount(".pane:first-of-type")) === nL + 1);

/* ===== 6. Split button and divider (I-14) ========================================================== */
await go();
await page.click(".pane:first-of-type .split-btn");
ok("6 the left strip's button shows design-review in the right pane", (await curDest(".drive")) === "design-review" && (await ev(() => document.querySelector(".drive").classList.contains("focused"))));
await go();
const w0 = await widthOf(".pane:first-of-type");
await page.focus(".divider");
ok("6 focusing the divider doesn't move pane focus; it reads its value", await ev(() => document.querySelector(".pane:first-of-type").classList.contains("focused") && document.querySelector(".divider").getAttribute("aria-valuenow") === "59" && document.querySelector(".divider").getAttribute("aria-valuemin") === "30" && document.querySelector(".divider").getAttribute("aria-valuemax") === "70"));
await page.keyboard.press("ArrowLeft");
ok("6 ← moves the divider 16px left", Math.abs((await widthOf(".pane:first-of-type")) - (w0 - 16)) <= 1);
await page.keyboard.press("ArrowRight");
await page.keyboard.press("ArrowRight");
ok("6 → moves it 16px right; aria-valuenow follows", Math.abs((await widthOf(".pane:first-of-type")) - (w0 + 16)) <= 1 && (await ev(() => document.querySelector(".divider").getAttribute("aria-valuenow"))) === "60");
await page.keyboard.press("Shift+ArrowLeft");
ok("6 a modified arrow doesn't resize", Math.abs((await widthOf(".pane:first-of-type")) - (w0 + 16)) <= 1);
await page.keyboard.press("Home");
ok("6 Home: the left pane at its 400px minimum", Math.abs((await widthOf(".pane:first-of-type")) - 400) <= 1);
ok("6 …and the 520px constraint is recomputed: the directory collapses, the preference is untouched", await ev(() => document.getElementById("directory-1").hidden && document.getElementById("directory-1").classList.contains("overlay") && !Object.keys(localStorage).some((k) => k.startsWith("aulora.dir."))));
await page.keyboard.press("End");
ok("6 End: the right pane at its 400px minimum", Math.abs((await widthOf(".drive")) - 400) <= 1);
await page.keyboard.press("Home");
await go("", "", { keepStorage: true });
ok("6 the ratio is stored and restored on load", Math.abs((await widthOf(".pane:first-of-type")) - 400) <= 1);
await go();
const dv = await center(".divider");
await page.mouse.move(dv[0], dv[1]);
await page.mouse.down();
await page.mouse.move(dv[0] - 100, dv[1], { steps: 8 });
ok("6 pointer drag: the divider shows its drag state", await ev(() => document.querySelector(".divider").classList.contains("dragging")));
await page.mouse.up();
ok("6 pointer drag follows the pointer (100px left)", Math.abs((await widthOf(".pane:first-of-type")) - (w0 - 100)) <= 1);
await page.mouse.move(dv[0] - 100, dv[1]);
await page.mouse.down();
await page.mouse.move(80, dv[1], { steps: 8 });
await page.mouse.up();
ok("6 a drag past the minimum is clamped at 400px", Math.abs((await widthOf(".pane:first-of-type")) - 400) <= 1);
await go("#doc-left");
const dl = await widthOf(".drive");
await page.focus(".divider");
await page.keyboard.press("ArrowRight");
ok("6 #doc-left: → grows the left (document) pane", Math.abs((await widthOf(".drive")) - (dl + 16)) <= 1);

/* ===== 7. Find (I-16) ============================================================================== */
await go();
await page.focus("#composer");
await page.keyboard.press("Control+f");
ok("7 Mod+F opens the conversation's find bar, focus in its field, named for the conversation", await ev(() => { const bar = document.querySelector(".pane:first-of-type .findbar"); return !!bar && !bar.hidden && document.activeElement === bar.querySelector("input") && bar.querySelector("input").getAttribute("aria-label") === "Find in design-review" && !!(bar.compareDocumentPosition(document.querySelector(".pane:first-of-type .log")) & Node.DOCUMENT_POSITION_FOLLOWING); }));
await page.keyboard.type("maps");
let fs = await findState(".pane:first-of-type");
ok("7 matches are highlighted and counted: 1 of 2", fs && fs.hits === 2 && fs.count === "1 of 2" && fs.cur === 0, fs);
await shot("find.png");
await page.keyboard.press("Enter");
ok("7 Enter: next (2 of 2)", (await findState(".pane:first-of-type")).count === "2 of 2");
await page.keyboard.press("Enter");
ok("7 …wraps to 1 of 2", (await findState(".pane:first-of-type")).count === "1 of 2");
await page.keyboard.press("Shift+Enter");
ok("7 Shift+Enter: previous, wrapping (2 of 2)", (await findState(".pane:first-of-type")).count === "2 of 2");
await page.keyboard.press("F3");
ok("7 F3: next", (await findState(".pane:first-of-type")).count === "1 of 2");
await page.keyboard.press("Shift+F3");
ok("7 Shift+F3: previous", (await findState(".pane:first-of-type")).count === "2 of 2");
await page.keyboard.press("Alt+Enter");
ok("7 Alt+Enter in the field does nothing", (await findState(".pane:first-of-type")).count === "2 of 2");
await page.click('.pane:first-of-type .findbar [aria-label="Previous match"]');
ok("7 the bar's buttons move too", (await findState(".pane:first-of-type")).count === "1 of 2");
await page.focus(".pane:first-of-type .findbar input");
await page.keyboard.press("Control+f");
ok("7 Mod+F while open selects the query again", await ev(() => { const i = document.querySelector(".pane:first-of-type .findbar input"); return document.activeElement === i && i.selectionStart === 0 && i.selectionEnd === 4; }));
await page.keyboard.type("zzz");
ok("7 no match reads No matches", (await findState(".pane:first-of-type")).count === "No matches");
await page.keyboard.press("Escape");
ok("7 Esc closes find, clears every highlight and returns focus to the composer", await ev(() => document.querySelector(".pane:first-of-type .findbar").hidden && !document.querySelector(".find-hit") && document.activeElement.id === "composer"));
await page.focus(".drive .page");
await page.keyboard.press("Control+f");
await page.keyboard.type("field");
fs = await findState(".drive");
ok("7 in the document: a bar above the page viewport, its blocks searched", fs?.focus && fs.hits >= 2 && /^1 of \d+$/.test(fs.count) && (await ev(() => document.querySelector(".drive .findbar input").placeholder === "Find in document")), fs);
ok("7 a selection elsewhere doesn't capture Mod+K in the find field: it opens the palette", await (async () => { await page.keyboard.press("Control+k"); const o = await paletteOpen(); await page.keyboard.press("Escape"); return o; })());
await page.keyboard.press("Escape");
ok("7 Esc returns focus to the document", (await active()).cls.includes("page"));
await page.keyboard.press("Control+Shift+k"); // in the document Ctrl+K is Insert link (selection, I-2)
await page.keyboard.press("Control+f");
ok("7 Mod+F while the palette is open is consumed", (await paletteOpen()) && (await ev(() => document.querySelector(".drive .findbar").hidden)));
await page.keyboard.press("Escape");
await go("", "?mac");
await page.focus("#composer");
await page.keyboard.press("Meta+f");
await page.keyboard.type("maps");
await page.keyboard.press("Meta+g");
ok("7 mac: ⌘G next", (await findState(".pane:first-of-type")).count === "2 of 2");
await page.keyboard.press("Meta+Shift+g");
ok("7 mac: ⇧⌘G previous", (await findState(".pane:first-of-type")).count === "1 of 2");
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await page.keyboard.press("Control+f");
ok("7 Mod+F in an empty pane does nothing", await ev(() => document.activeElement === document.querySelector(".pane-empty button") && ![...document.querySelectorAll(".findbar")].some((b) => !b.hidden)));

/* ===== 8. Wording, and the spec carries every council decision ===================================== */
const spec = readFileSync(FILE, "utf8").split("-->")[0];
for (const [label, text] of [
  ["I-12 says entirely inside", "entirely inside the conversation's message viewport"],
  ["I-4 separates close from dismiss", "\"Dismiss\" means exactly three external events"],
  ["I-4 type-ahead includes Space", "A Space typed while a"],
  ["I-9 overlay focus", "Opening it moves focus to its filter"],
  ["I-6 server switch", "Server switch (a Server entry"],
  ["I-15 records ⌘⌥ as a deliberate difference from browsers", "deliberately differs from"],
  ["(a) table row renamed", "Show in the other pane        Ctrl+\\"],
  ["(b) call keys are dispatch step 3", "3. Call-safety keys."],
  ["(c) connector adjacency", "drawn only while the two content viewports are adjacent"],
  ["(d) registry and rebinding", "Settings ▸ Keyboard"],
  ["(d) Pinyin grab", "Microsoft Pinyin takes Ctrl+Shift+F"],
  ["(d) macOS Insert Link key equivalent", "performKeyEquivalent:"],
  ["(d) Edit menu", "Edit ▸ Insert Link"],
  ["(d) layout labels", "Ctrl+# on German"],
  ["5 macOS ⌘W decision", "File ▸ Close Window"],
  ["6 divider rules", "The pane minimum is min(400px, half the combined width)"],
  ["F1 layout resolution", "Layout resolution. Every binding"],
  ["F1 reserved chords by produced character", "compared by what the"],
  ["F2 zoom ignores the Shift + needs", "The Shift the layout needs to"],
  ["F3 narrow-window fallback", "The window's minimum width is 640px"],
  ["F3 resize clamp is temporary", "A window-resize"],
  ["F4 ⌘W fresh press only", "NSEvent.isARepeat false"],
  ["F4 call keys while Aulora is active", "while Aulora is the active app"],
  ["F5 document pending comments per view", "A document's pending-comment draft is per document view"],
  ["F6 empty pane exception", "(unless the pane is empty; see"],
  ["F7 shortcuts while a menu is open", "Commands  An app shortcut pressed while a menu is open"],
  ["7 Find rule", "I-16 Find."],
  ["7 editor-local keys", "Editor-local keys."],
  ["Open items list", "Open items for Rust tests"],
  ["owner: I-14 Window rule", "Window    Windows and Linux, closing the window: the window's ×, Alt+F4 and the taskbar's Close"],
  ["owner: tray menu items in order", "The tray menu offers, in this order: Mute, Deafen, Leave call, Show Aulora, Quit"],
  ["owner: quit during a call confirms", "Quitting during a call, from the\n                   tray or any other path, asks first"],
  ["owner: I-15 step 3 names the tray next to macOS", "Windows and\n            Linux: where a system tray exists, closing the window during a call keeps Aulora in the\n            tray"],
  ["owner: I-6 lists Next tab and Previous tab as Commands", "\"Next tab\" and \"Previous tab\" are listed (group\n       Commands)"],
  ["owner: I-7 points at the palette", "Next tab and Previous tab are also palette commands (I-6 Commands)"],
  ["owner: table rows name the palette", "palette Commands (I-6)"],
  ["owner: I-16 Find in feature views", "Board, GitHub, Calendar and Meetings (decided 16 December 2026): Find searches within"],
  ["owner: I-16 each feature view is a Rust test", "The mockup draws none of these views, so each one is a Rust test (open item 26)"],
]) ok(`8 spec: ${label}`, spec.includes(text));
// Tray behaviour completed (owner, 16 December 2026). Whitespace-normalised so rewrapping can't hide a rule.
const flat = spec.replace(/\s+/g, " ");
for (const [label, text] of [
  ["tray: the rule is read when the window closes", "The rule is chosen when the window closes, from the tray state at that moment, never from startup"],
  ["tray: with a tray, closing outside a call keeps Aulora running", "the window closes and Aulora keeps running in the system tray, in or outside a call, so notifications keep arriving"],
  ["tray: the Settings option and its default", "the Settings option \"Quit Aulora when its window closes\" is off (the default)"],
  ["tray: no tray or the option on quits", "No tray exists, or that option is on: closing the window quits Aulora. Outside a call it quits at once."],
  ["tray: no-tray close during a call asks", "During a call it asks first: a dialog \"Leave the call and close Aulora?\" with \"Leave and close\" and \"Cancel\""],
  ["tray: Cancel is the default and Esc", "Cancel is the default button and Esc; it keeps the window and the call. Confirming leaves the call and quits."],
  ["tray: Windows detection", "Shell_NotifyIcon(NIM_ADD) succeeds; the icon is added again on the TaskbarCreated message"],
  ["tray: Linux detection", "when org.kde.StatusNotifierWatcher has an owner on the session bus, reports IsStatusNotifierHostRegistered true and accepted Aulora's item"],
  ["tray: Linux follows host changes", "NameOwnerChanged and its StatusNotifierHostRegistered / Unregistered signals"],
  ["tray: stock GNOME has none", "Stock GNOME has no host, so it has no tray."],
  ["tray: losing the tray reopens the window", "If the tray goes away while the window is closed, the window reopens"],
  ["tray: option disabled without a tray", "with no tray it shows on and disabled"],
  ["tray: macOS keeps I-14 Nothing", "macOS keeps I-14 Nothing: closing the window never quits and there is no tray option"],
  ["tray: I-15 step 3 names the no-tray dialog", "Where none exists (stock GNOME), closing the window during a call asks \"Leave the call and close Aulora?\""],
  ["tray: item 3 tests the no-tray path", "With no tray (stock GNOME, Wayland and X11): ×, Alt+F4 and the dash's or overview's close each show \"Leave the call and close Aulora?\" with Cancel as the default button"],
  ["tray: item 3 confirming exits", "\"Leave and close\" leaves the call (the other participants see Aulora leave) and the process exits"],
  ["tray: item 27 is the close rule and tray detection", "27. The close rule outside a call and tray detection (I-14 Window), Windows and Linux."],
  ["tray: item 27 covers notifications in the tray", "a message that arrives then raises a system notification"],
  ["tray: item 27 lists Linux desktops", "KDE Plasma and GNOME with an AppIndicator extension have one; stock GNOME, an X11 desktop with only an XEmbed tray and a Flatpak without access to the watcher have none"],
]) ok(`8 spec: ${label}`, flat.includes(text));
ok("8 spec: no item still leaves the no-tray desktop or the close outside a call open", !/Decide: a Linux desktop with no tray|Closing the window outside a call is not part of this decision/.test(flat));
ok("8 spec: FROZEN marker heads the header", /^<!doctype html>\n<!--\nFROZEN reference design · 16 December 2026 · changes need owner approval\n/.test(readFileSync(FILE, "utf8")));
ok("8 spec: the owner amendment sits directly below the FROZEN marker", /^<!doctype html>\n<!--\nFROZEN reference design · 16 December 2026 · changes need owner approval\nAmended 16 December 2026 with owner approval: items 3, 13, 25 decided; tray behaviour completed\n/.test(readFileSync(FILE, "utf8")));
ok("8 spec: I-15 no longer calls next and previous tab the open exception", !spec.includes("next and previous tab are the open exception"));
ok("8 spec: no open item still asks for the three owner decisions", !/Decide between minimising to the tray|Add one, or record them as the exception|no-op or a feature search: decide/.test(spec));
ok("8 spec: Ctrl+E no longer cites a GTK Emacs theme as a grab", !/Ctrl\+E \(GTK Emacs/.test(spec));
ok("8 spec: open items numbered 1…27 in order", (spec.slice(spec.lastIndexOf("Open items for Rust tests")).split("Mockup notes")[0].match(/^ {2,3}\d+\. /gm) || []).map((x) => +x.trim().slice(0, -1)).join() === Array.from({ length: 27 }, (_, i) => i + 1).join());
ok("8 spec: the old row name is gone", !spec.includes("Open in the other pane        Ctrl+\\"));
ok("8 spec: I-1 … I-16 in order", (spec.match(/^ {2}I-(\d+) /gm) || []).map((s) => +s.trim().slice(2)).join() === Array.from({ length: 16 }, (_, i) => i + 1).join());

/* ===== BRIEF numbers for the new surfaces ========================================================== */
await go();
await page.focus("#composer");
await page.keyboard.press("Control+f");
await page.keyboard.type("maps");
await targets("find bar open");
let tt = await typeStats();
ok("BRIEF find bar: sizes and weights in range", tt.sizes.every((s) => allowedSizes.has(s)) && tt.weights.every((w) => allowedWeights.has(w)), tt);
await page.keyboard.press("Escape");
await page.keyboard.press("Control+Shift+m");
tt = await typeStats();
ok("BRIEF toast: sizes and weights in range", tt.sizes.every((s) => allowedSizes.has(s)) && tt.weights.every((w) => allowedWeights.has(w)), tt);
await shot("toast.png");
await page.keyboard.press("Control+k");
await page.keyboard.type("link");
await targets("palette Commands");
await page.keyboard.press("Escape");

ok("no page errors", errs.length === 0, errs);
console.log(`\n${pass} passed, ${fail} failed, ${pass + fail} total`);
await browser.close();
process.exitCode = fail ? 1 : 0;
