import { page, ok, ev, go, active, ACCENT, center, curDest, tabCount, announced, paletteOpen, settle, fire } from "./harness.mjs";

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
