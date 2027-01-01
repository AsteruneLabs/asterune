import start from "./asterune-studio.js";
import { program } from "./program.js";

const STUDIO = new URL("./asterune-studio.wasm.gz", import.meta.url);
const canvas = document.getElementById("asterune");
const tell = (event, detail) =>
  canvas.dispatchEvent(new CustomEvent(event, { detail, bubbles: true }));

addEventListener("error", ({ error }) => {
  if (error?.name === "PanicError") tell("asterune:failed", { why: error.message });
});

try {
  if (!navigator.gpu) {
    throw new Error(
      "Studio requires WebGPU. Open this page in a browser with WebGPU enabled.",
    );
  }
  const compiled = parent !== window && parent.asteruneProgram;
  const studio =
    compiled ||
    program(STUDIO, (loaded, total) =>
      tell("asterune:progress", { part: "studio", loaded, total }),
    );
  await start({ module_or_path: studio });
} catch (error) {
  console.error(error);
  tell("asterune:failed", { why: error.message ?? String(error) });
}
