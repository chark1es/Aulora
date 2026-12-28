// Starts one Wasm entry. The client itself is Rust. Nothing here waits at the top
// level, so that a browser which can't do that still gets to the words below.
const OLD =
  "This browser is too old for Aulora. It needs Safari 16, Chrome or Edge 108, or Firefox 102, or a newer one. " +
  "Update it, or open this page in another browser.";

/** Why this can't work here, if it can't. The README has the list behind the versions. */
function obstacle() {
  // Without it, browsers leave out some of what comes next, whatever their age.
  if (!isSecureContext) return "Aulora needs an encrypted connection. Open this address with https:// in front.";
  const able =
    typeof AbortSignal.timeout === "function" &&
    typeof crypto.randomUUID === "function" &&
    typeof WebAssembly.instantiateStreaming === "function" &&
    "locks" in navigator &&
    CSS.supports("height", "100dvh");
  return able ? null : OLD;
}

function say(text) {
  const [status, late] = document.querySelectorAll("#starting p");
  if (status) status.textContent = text;
  late?.remove();
  document.querySelector("#starting .late")?.classList.add("now");
}

async function start() {
  try {
    const theme = localStorage.getItem("aulora.theme");
    if (["light", "system"].includes(theme)) document.documentElement.dataset.theme = theme;
    // Whoever wants their own messages on the right. The key is that of 1.x.
    const side = localStorage.getItem("aulora.messageAlignment.v1");
    if (side === "right") document.documentElement.dataset.ownSide = side;
  } catch {
    // Storage can be switched off. Dark is the default.
  }
  const why = obstacle();
  if (why) return say(why);
  let arrived = false;
  try {
    const [{ default: init }, file] = await Promise.all([
      import("./__SCRIPT__"),
      fetch(new URL("./__WASM__", import.meta.url)),
    ]);
    arrived = file.ok;
    await init({ module_or_path: file });
    document.getElementById("starting")?.remove();
  } catch (error) {
    console.error(error);
    // A connection that breaks while a file comes is a `TypeError`.
    const missing = !arrived || error instanceof TypeError;
    say(
      missing
        ? "Aulora couldn't be loaded. Check your connection, then reload."
        : "Aulora couldn't start in this browser. Update it, then reload.",
    );
  }
}

start().catch(() => say(OLD));
