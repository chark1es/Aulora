import { readFileSync } from "node:fs";
import { FILE, page, ok, ev, go, active, center, curDest, tabCount, announced, paletteOpen, settle, shot, LONG, fx, stripClear, targets, typeStats, allowedSizes, allowedWeights, clearAnnounce, widthOf, findState } from "./harness.mjs";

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
const nL = await tabCount(".pane:first-of-type");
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
