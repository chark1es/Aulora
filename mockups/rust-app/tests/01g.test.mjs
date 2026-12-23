// Aulora Rust GUI: acceptance checks for the 01g reference mockup (mockups/rust-app/01g-ember-loam.html).
// The 01e and 01f suites, updated where 01g changes a rule, plus the 01g council decisions and findings.
// Each check name starts with the I-rule group or the council item it covers. Run it as tests/README.md says;
// the Rust team can point the same assertions at the app through its accessibility tree.
import { browser, errs, fail, ok, pass } from "./harness.mjs";

await import("./formatting.mjs");
await import("./focus.mjs");
await import("./tabs.mjs");
await import("./layout.mjs");
await import("./shortcuts.mjs");
await import("./interaction.mjs");
await import("./unread.mjs");

ok("no page errors", errs.length === 0, errs);
console.log(`\n${pass} passed, ${fail} failed, ${pass + fail} total`);
await browser.close();
process.exitCode = fail ? 1 : 0;
