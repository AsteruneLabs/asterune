const waiting = new Set();

const Context = globalThis.AudioContext;
if (Context) {
  globalThis.AudioContext = class extends Context {
    constructor(...options) {
      super(...options);
      waiting.add(this);
    }
  };
}

export function startSoundOnInput() {
  const start = () => {
    for (const context of waiting) {
      if (context.state !== "suspended") waiting.delete(context);
      else context.resume().then(() => waiting.delete(context), () => {});
    }
  };
  for (const input of ["pointerdown", "pointerup", "touchend", "keydown"]) {
    addEventListener(input, start, { capture: true, passive: true });
  }
}
