// Starts one Wasm entry. The client itself is Rust.
import init from "./__SCRIPT__";

try {
  const theme = localStorage.getItem("aulora.theme");
  if (["light", "system"].includes(theme)) document.documentElement.dataset.theme = theme;
} catch {
  // Storage can be switched off. Dark is the default.
}
try {
  await init({ module_or_path: new URL("./__WASM__", import.meta.url) });
  document.getElementById("starting")?.remove();
} catch (error) {
  console.error(error);
  const [text, late] = document.querySelectorAll("#starting p");
  // What a browser says about a file that didn't arrive.
  const missing = error instanceof TypeError;
  if (text)
    text.textContent = missing
      ? "Aulora couldn't be loaded. Check your connection, then reload."
      : "Aulora couldn't start in this browser. Update it, then reload.";
  late?.remove();
  document.querySelector("#starting .late")?.classList.add("now");
}
