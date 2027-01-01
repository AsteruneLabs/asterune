import { spawn } from "node:child_process";
import fs from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";

const FRAMES = 5;
const PATIENCE = 10 * 60_000;

const args = process.argv.slice(2);
const option = (name, otherwise) => {
  const at = args.indexOf(name);
  return at >= 0 ? args.splice(at, 2)[1] : otherwise;
};
const firefox = option("--firefox", "firefox");
const until = option("--until", "");
if (args.length !== 1 || !firefox || until === undefined) {
  console.error("usage: node engine/scripts/play-web-export.mjs <folder> [--until <text>] [--firefox <program>]");
  process.exit(2);
}
const folder = path.resolve(args[0]);

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
const server = http.createServer(async (request, response) => {
  const asked = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
  try {
    const bytes = await fs.readFile(path.join(folder, asked.endsWith("/") ? `${asked}index.html` : asked));
    response.setHeader("content-type", TYPES[path.extname(asked)] ?? (asked.endsWith("/") ? TYPES[".html"] : "application/octet-stream"));
    response.end(bytes);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));

const profile = await fs.mkdtemp(path.join(os.tmpdir(), "asterune-web-export-"));
await fs.writeFile(
  path.join(profile, "user.js"),
  ["dom.webgpu.enabled", "gfx.webgpu.ignore-blocklist"].map((name) => `user_pref("${name}", true);\n`).join(""),
);
const browser = spawn(firefox, ["--headless", "--no-remote", "--profile", profile, "--remote-debugging-port", "0"], {
  detached: true,
  stdio: ["ignore", "ignore", "pipe"],
});

const errors = [];
let logged = until === "";
let failed;
try {
  await play();
} catch (error) {
  failed = error;
}
try {
  process.kill(-browser.pid, "SIGKILL");
} catch {}
server.close();
await fs.rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
if (failed || errors.length > 0) {
  console.error(`[play-web-export] ${failed?.message ?? `the game reported ${errors.length} errors`}`);
  process.exit(1);
}
process.exit(0);

async function play() {
  const address = await new Promise((resolve, reject) => {
    let said = "";
    browser.on("error", reject);
    browser.on("exit", () => reject(new Error(`Firefox stopped as it started: ${said}`)));
    browser.stderr.on("data", (data) => {
      said += data;
      const found = said.match(/WebDriver BiDi listening on (ws:\/\/\S+)/);
      if (found) resolve(found[1]);
    });
  });
  const socket = new WebSocket(`${address}/session`);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = () => reject(new Error("Firefox takes no commands"));
  });
  const waiting = new Map();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    if (message.method === "log.entryAdded") return heard(message.params);
    const answer = waiting.get(message.id);
    waiting.delete(message.id);
    if (message.type === "error") answer?.reject(new Error(message.message));
    else answer?.resolve(message.result);
  };
  let sent = 0;
  const send = (method, params) =>
    new Promise((resolve, reject) => {
      waiting.set(++sent, { resolve, reject });
      socket.send(JSON.stringify({ id: sent, method, params }));
    });

  await send("session.new", { capabilities: {} });
  await send("session.subscribe", { events: ["log.entryAdded"] });
  await send("script.addPreloadScript", {
    functionDeclaration: `() => {
      addEventListener("asterune:started", () => { globalThis.gameStarted = true; });
      addEventListener("asterune:failed", ({ detail }) => { globalThis.gameFailed = detail.why; });
    }`,
  });
  const { contexts } = await send("browsingContext.getTree", {});
  const { context } = contexts[0];
  const began = Date.now();
  const seconds = () => ((Date.now() - began) / 1000).toFixed(1);
  await send("browsingContext.navigate", { context, url: `http://localhost:${server.address().port}/`, wait: "complete" });
  let started = false;
  while (Date.now() - began < PATIENCE) {
    const { result } = await send("script.evaluate", {
      expression: "JSON.stringify([globalThis.gameStarted ?? false, globalThis.gameFailed ?? null, globalThis.asteruneDrawn ?? 0])",
      target: { context },
      awaitPromise: false,
    });
    const [now, why, frames] = JSON.parse(result.value);
    if (why !== null) throw new Error(`the game could not start: ${why}`);
    if (now && !started) console.log(`[play-web-export] started after ${seconds()} s`);
    started = now;
    if (started && frames >= FRAMES && logged) {
      console.log(`[play-web-export] ${frames} frames drawn after ${seconds()} s`);
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  const missing = logged ? `fewer than ${FRAMES} frames` : `no ${JSON.stringify(until)}`;
  throw new Error(started ? `${missing} in ${seconds()} s` : `not started after ${seconds()} s`);
}

function heard({ level, text }) {
  console.log(text);
  logged ||= text?.includes(until) ?? false;
  if (level === "error" || /\bERROR\b/.test(text ?? "")) errors.push(text);
}
