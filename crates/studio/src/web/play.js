const games = new Map();

export function shareProgram(module) {
  globalThis.asteruneProgram = module;
}

export function openGame(number, label, args, environment, hear, drew) {
  const frame = document.createElement("iframe");
  frame.title = `Playtest: ${label}`;
  frame.tabIndex = -1;
  Object.assign(frame.dataset, { run: number, arguments: args, environment });
  Object.assign(frame.style, {
    position: "fixed",
    inset: 0,
    width: "100%",
    height: "100%",
    border: 0,
    zIndex: -1,
    pointerEvents: "none",
  });
  frame.addEventListener("asterune:drawn", () => drew());
  const game = { label, frame, waiting: [] };
  game.listen = ({ source, data }) => {
    if (source !== frame.contentWindow) return;
    if (data.ready !== undefined) {
      for (const line of game.waiting) source.postMessage({ line });
      game.waiting = undefined;
    } else hear(data);
  };
  addEventListener("message", game.listen);
  frame.src = `${location.pathname}?play=${encodeURIComponent(label)}`;
  document.body.append(frame);
  games.set(number, game);
}

export function closeGame(number) {
  const game = games.get(number);
  if (!game) return;
  removeEventListener("message", game.listen);
  game.frame.remove();
  games.delete(number);
}

export function sayToGame(number, line) {
  const game = games.get(number);
  if (game?.waiting) game.waiting.push(line);
  else game?.frame.contentWindow.postMessage({ line });
}

const newest = (label) => [...games.values()].findLast((game) => game.label === label)?.frame;

export const gameCanvas = (label) => {
  const frame = newest(label);
  if (!frame?.contentWindow?.asteruneDrawn) return undefined;
  return frame.contentDocument.getElementById("asterune") ?? undefined;
};

export const gameDrawn = (label) => {
  const frame = newest(label);
  const drawn = frame?.contentWindow?.asteruneDrawn;
  return drawn ? Number(frame.dataset.run) * 2 ** 32 + drawn : 0;
};
