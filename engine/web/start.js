import start from "./asterune-player.js";
import { program } from "./program.js";

const PLAYER = new URL("./asterune-player.wasm.gz", import.meta.url);
const canvas = document.getElementById("asterune");
canvas.dataset.fonts ??= new URL("./fonts/", import.meta.url).href;
const tell = (event, detail) =>
  canvas.dispatchEvent(new CustomEvent(event, { detail, bubbles: true }));

addEventListener("error", ({ error }) => {
  if (error?.name === "PanicError") tell("asterune:failed", { why: error.message });
});

try {
  if (location.protocol === "file:") {
    throw new Error("A game has to come from a web server; this page was opened from a folder.");
  }
  if (!navigator.gpu) {
    throw new Error(
      "This browser cannot draw the game: it has no WebGPU. A current Chrome, Edge or Safari has it, and Firefox on some systems.",
    );
  }
  const player = program(PLAYER, (loaded, total) =>
    tell("asterune:progress", { part: "player", loaded, total }),
  );
  await start({ module_or_path: player });
} catch (error) {
  console.error(error);
  tell("asterune:failed", { why: error.message ?? String(error) });
}
