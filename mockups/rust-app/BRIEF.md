# Aulora all-Rust redesign: desktop mockup brief

Aulora is a self-hosted team chat app (see the repo README.md). It is being rebuilt from scratch as an all-Rust app for desktop and mobile. These HTML files are static visual mockups. They are used to compare design directions before any Rust code is written. `00-first-look.html` is the first study. A three-model review found the problems listed under "Base rules", and every variation must fix them.

## Product scope every variation must show

- A persistent left sidebar with sections for Chat & Calls, Meetings, Board (kanban), Notes, GitHub, Calendar (Google Calendar) and Drive (Google Drive).
- More than one server/workspace is visible. A client can join several servers. Show it with a server rail, or with an open switcher.
- Self-presence for the current user.
- First-class tabs and split screen: the user works across sections or documents side by side.
- Drive files are viewed and edited inside the app. They never open in a browser.

## Base rules (from the council review of 00)

1. **Color tokens.** Define every UI color as a semantic CSS custom property on `:root`. Name the properties after the token names in `packages/tokens/src/colors.ts` (`bg`, `surface-1/2/3`, `border`, `text`, `text-muted`, `accent`, `accent-text`, `accent-soft`, `on-accent`, `secondary`, `danger`, `rail`, …). Add new semantic tokens only when needed, and list them in the header comment as proposals. Raw hex values are allowed only inside illustration SVGs.
2. **Type.** Use at most 6 font sizes. Use static weights only: 400, 500, 600, 700. Variable-axis weights like 450 or 550 are not allowed. Google Fonts are fine for the mockup. The header comment must name the fonts and confirm they are OFL, so they can be bundled in the Rust app.
3. **Spacing.** Use a 4px-based spacing scale as custom properties, and use it consistently. Avoid one-off pixel values.
4. **One selection style.** The focused pane must be clearly marked, for example with an accent edge or tab bar. The unfocused pane must be visibly quieter. Do not show two competing "selected" treatments in the sidebar.
5. **Show the interactions in the frame**, not only in comments. Include at least 3 of these:
   - a hovered message with its action bar showing
   - a collaborator's live cursor or selection in a document
   - the split divider in its active or drag state
   - a tab being dragged, with its insertion line
   - a reaction pill just pressed
   - a focused input with a visible focus ring
6. **Tabs.**
   - At least one tab strip has 4 or more tabs, including a truncated title or an overflow affordance.
   - The close ✕ shows only on the active or hovered tab.
   - The close ✕ is a separate hit target of about 24px.
7. **Accessibility.**
   - Text contrast meets WCAG AA.
   - Input borders, focus rings and checkbox borders reach at least 3:1, including on light document surfaces.
   - Presence is not shown by color alone. Use shape too: for example a filled dot for online, a crescent or ring for away, and a hollow dot for offline.
   - Message actions are reachable by keyboard.
8. **Buildable in a native Rust GUI.**
   - No `backdrop-filter`, blend modes, variable-font axes, or heavy blur.
   - Inline mention highlights are flat backgrounds without padding or radius.
   - Solid fills, borders, subtle shadows, rounded rects and crisp text are fine.
9. **Documents are structured blocks** (heading, paragraph, table, checklist, comment anchor). Show the caret or selection and the active format toggles in the toolbar. Do not imply a generic web `contenteditable`.
10. **One icon language.** Third-party marks (Google, GitHub) use a single consistent treatment.
11. **Identity.** Each variation picks 2–3 *signature moves* that make it recognizably Aulora even with all the sample artwork removed, and names them in the header comment.
    - Keep the Aulora mark. The SVG is in the existing web favicon/logo assets; search under `apps/web`.
    - The Ember accent (#FF9B68 family) is Aulora's brand signal. A variation may push its palette elsewhere, but must keep an Ember thread somewhere.
12. **Forbidden aesthetics:**
    - default component-library looks
    - purple/blue gradients
    - glassmorphism
    - cookie-cutter dashboard card grids
    - generic "AI app" styling
13. **File format.**
    - One self-contained HTML file per variation in `mockups/rust-app/`: inline CSS, and minimal inline JS only for hover or tab states.
    - Use a fixed `1440px × 900px` body. Never use `vh`, `vw`, `dvh` or `%` heights on html/body.
    - Draw the app's own window chrome. Do not draw a browser bar.
    - Use realistic synthetic content only: invented people and files. No real people's data.
14. **Screenshot.** Render each file at 1440×900 in headless Chromium (Playwright or Chrome is available, or install it under /tmp). Save a PNG to `mockups/rust-app/shots/<same-basename>.png`.

## Header comment template (top of every file)

```
Variation NN: <Name>
Character: <one sentence>
Signature moves: <2–3 bullets>
Layout / sidebar: …
Tabs & split: …
Type: <fonts, why, OFL>
Palette: <token → value list>
Rust notes: <anything that would be costly to build>
```
