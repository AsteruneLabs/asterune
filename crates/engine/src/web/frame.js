export const given = (name) => frameElement?.dataset[name];

export function hearLines(hear) {
  addEventListener("message", ({ source, data }) => {
    if (source === parent && typeof data?.line === "string") hear(data.line);
  });
}

export const tellAround = (message) => parent.postMessage(message);

export function drawn() {
  globalThis.asteruneDrawn = (globalThis.asteruneDrawn ?? 0) + 1;
  frameElement?.dispatchEvent(new Event("asterune:drawn"));
}
