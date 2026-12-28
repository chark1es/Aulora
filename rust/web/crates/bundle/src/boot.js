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
  const text = document.querySelector("#starting p");
  if (text) text.textContent = "Aulora couldn't start in this browser. Update it, then reload.";
}
