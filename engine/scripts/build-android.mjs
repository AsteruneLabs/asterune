import fs from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { capture, run } from "./_run.mjs";
import { writeLicenses } from "./_licenses.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const repo = path.resolve(root, "..");
const android = path.join(root, "platform", "android");
const API = 29;

const ABIS = {
  "arm64-v8a": { target: "aarch64-linux-android", clang: "aarch64-linux-android" },
  x86_64: { target: "x86_64-linux-android", clang: "x86_64-linux-android" },
};

function fail(message) {
  console.error(`[build-android] ${message}`);
  process.exit(1);
}

const args = process.argv.slice(2);
const debug = args.includes("--debug");
const install = args.includes("--install");
const check = args.includes("--check");
const abis = [];
let player = null;
let rustGame = null;
let rustRole = "offline";
let appId = null;
let appName = null;
let appVersion = null;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--abi" && args[i + 1]) abis.push(args[++i]);
  else if (args[i] === "--player" && args[i + 1]) player = path.resolve(args[++i]);
  else if (args[i] === "--rust-game" && args[i + 1]) rustGame = path.resolve(args[++i]);
  else if (args[i] === "--role" && args[i + 1]) rustRole = args[++i];
  else if (args[i] === "--app-id" && args[i + 1]) appId = args[++i];
  else if (args[i] === "--name" && args[i + 1]) appName = args[++i];
  else if (args[i] === "--version" && args[i + 1]) appVersion = args[++i];
}
let manifest = null;
if (player) {
  const file = path.join(player, "asterune.player.json");
  if (!existsSync(file)) fail(`${player} has no asterune.player.json: export the game first`);
  manifest = JSON.parse(await fs.readFile(file, "utf8"));
  appName ??= manifest.app?.displayName || manifest.name || "Asterune Game";
  appVersion ??= manifest.app?.version || "1.0.0";
  appId ??= (manifest.app?.id || `game.${manifest.name || "asterune"}`)
    .toLowerCase()
    .split(".")
    .map((part) => part.replace(/[^a-z0-9_]/g, "_").replace(/^([^a-z])/, "g$1"))
    .filter(Boolean)
    .join(".");
  if (!appId.includes(".")) appId = `game.${appId}`;
}
if (rustGame && !player) fail("--rust-game packages an exported game: give its folder with --player");
if (!["offline", "client"].includes(rustRole)) fail(`--role is offline or client, not ${rustRole}`);
if (abis.length === 0) abis.push(...Object.keys(ABIS));
for (const abi of abis) {
  if (!ABIS[abi]) fail(`unknown ABI ${abi} (known: ${Object.keys(ABIS).join(", ")})`);
}

const sdk =
  process.env.ANDROID_HOME ||
  process.env.ANDROID_SDK_ROOT ||
  [
    path.join(os.homedir(), "Android", "Sdk"),
    path.join(os.homedir(), "Library", "Android", "sdk"),
    process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, "Android", "Sdk"),
  ].find((candidate) => candidate && existsSync(candidate));
if (!sdk || !existsSync(sdk)) fail("no Android SDK: set ANDROID_HOME");

function newestNdk() {
  const dir = path.join(sdk, "ndk");
  if (!existsSync(dir)) return null;
  const versions = readdirSync(dir).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  return versions.length ? path.join(dir, versions[versions.length - 1]) : null;
}
const ndk = process.env.ANDROID_NDK_HOME || newestNdk();
if (!ndk || !existsSync(ndk)) fail(`no NDK: install one with Android Studio's SDK Manager, or set ANDROID_NDK_HOME`);

const hostTag = process.platform === "darwin" ? "darwin-x86_64" : process.platform === "win32" ? "windows-x86_64" : "linux-x86_64";
const toolchain = path.join(ndk, "toolchains", "llvm", "prebuilt", hostTag);
const bin = path.join(toolchain, "bin");
const exe = process.platform === "win32" ? ".cmd" : "";

const javaHome =
  check ||
  process.env.JAVA_HOME ||
  [
    "/var/lib/flatpak/app/com.google.AndroidStudio/current/active/files/extra/jbr",
    "/opt/android-studio/jbr",
    path.join(os.homedir(), "android-studio", "jbr"),
    "/Applications/Android Studio.app/Contents/jbr/Contents/Home",
    "C:\\Program Files\\Android\\Android Studio\\jbr",
  ].find((candidate) => existsSync(path.join(candidate, "bin", process.platform === "win32" ? "javac.exe" : "javac")));
if (!javaHome) fail("no JDK with javac: set JAVA_HOME (Android Studio ships one in its jbr folder)");

const profile = debug ? "debug" : "release";
const cargoDir = debug ? "debug" : "dist";

async function rustGameLibrary(abi, env) {
  const { execFileSync } = await import("node:child_process");
  const command = ["run", "-q", "-p", "asterune-cli", "--", "build", rustGame, "--target", "android", "--abi", abi, "--role", rustRole, "--json"];
  if (!debug) command.push("--shipping");
  console.log(`[build-android] ${abi}: cargo ${command.join(" ")}`);
  const output = execFileSync("cargo", command, { cwd: repo, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  const built = output
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line))
    .find((line) => line.kind === "built" && line.abi === abi);
  if (!built) fail(`asterune build made no library for ${abi}`);
  return built.library;
}

for (const abi of abis) {
  const { target, clang } = ABIS[abi];
  const upper = target.toUpperCase().replaceAll("-", "_");
  const lower = target.replaceAll("-", "_");
  const env = {
    ...process.env,
    ANDROID_NDK_HOME: ndk,
    [`CC_${lower}`]: path.join(bin, `${clang}${API}-clang${exe}`),
    [`CXX_${lower}`]: path.join(bin, `${clang}${API}-clang++${exe}`),
    [`AR_${lower}`]: path.join(bin, `llvm-ar${process.platform === "win32" ? ".exe" : ""}`),
    [`CARGO_TARGET_${upper}_LINKER`]: path.join(bin, `${clang}${API}-clang${exe}`),
  };
  const packages = rustGame ? ["-p", "asterune-bridge-jni"] : ["-p", "asterune-android", "-p", "asterune-bridge-jni"];
  const cargo = [check ? "clippy" : "build", ...packages, "--target", target];
  if (check) cargo.push("--", "-D", "warnings");
  else if (!debug) cargo.push("--profile", "dist");
  console.log(`[build-android] ${abi}: cargo ${cargo.join(" ")}`);
  await run("cargo", cargo, { cwd: repo, env });
  if (check) continue;

  const libs = path.join(android, "app", "src", "main", "jniLibs", abi);
  await fs.mkdir(libs, { recursive: true });
  for (const lib of rustGame ? ["libasterune_bridge.so"] : ["libasterune_game.so", "libasterune_bridge.so"]) {
    await fs.copyFile(path.join(repo, "target", target, cargoDir, lib), path.join(libs, lib));
  }
  if (rustGame) {
    const built = await rustGameLibrary(abi, env);
    await fs.copyFile(built, path.join(libs, "libasterune_game.so"));
  }
  await fs.copyFile(
    path.join(toolchain, "sysroot", "usr", "lib", target, "libc++_shared.so"),
    path.join(libs, "libc++_shared.so"),
  );
}

if (check) {
  console.log(`[build-android] ${abis.join(" + ")}: clean`);
  process.exit(0);
}

const jniLibs = path.join(android, "app", "src", "main", "jniLibs");
for (const stale of readdirSync(jniLibs)) {
  if (!abis.includes(stale)) await fs.rm(path.join(jniLibs, stale), { recursive: true, force: true });
}

const properties = path.join(android, "local.properties");
if (!existsSync(properties)) {
  await fs.writeFile(properties, `sdk.dir=${sdk.replaceAll("\\", "\\\\")}\n`);
}
const flavor = player ? "player" : "bridge";
const gameAssets = path.join(android, "app", "src", "player", "assets", "game");
await fs.rm(gameAssets, { recursive: true, force: true });
if (player) {
  await fs.cp(player, gameAssets, { recursive: true });
}

const assets = path.join(android, "app", "src", "main", "assets");
await fs.mkdir(assets, { recursive: true });
await writeLicenses({ repo, program: player ? "android" : "bridge-jni", target: ABIS[abis[0]].target, directory: assets });

const gradle =
  process.platform === "win32"
    ? {
        command: path.join(javaHome, "bin", "java.exe"),
        args: ["-Xmx64m", "-Xms64m", "-Dorg.gradle.appname=gradlew", "-jar", path.join(android, "gradle", "wrapper", "gradle-wrapper.jar")],
      }
    : { command: path.join(android, "gradlew"), args: [] };
const Flavor = flavor[0].toUpperCase() + flavor.slice(1);
const task = `assemble${Flavor}${debug ? "Debug" : "Release"}`;
const asteruneBuild = JSON.parse(
  await capture("cargo", ["run", "-q", "-p", "asterune-cli", "--", "--version", "--json"], { cwd: repo }),
);
const gradleArgs = [
  task,
  "--console=plain",
  "-q",
  `-PasteruneVersion=${asteruneBuild.version}`,
  `-PasteruneVersionCode=${asteruneBuild.androidVersionCode}`,
];
if (player) {
  gradleArgs.push(`-PplayerAppId=${appId}`, `-PplayerName=${appName}`, `-PplayerVersion=${appVersion}`);
}
console.log(`[build-android] gradle ${task}${player ? ` (${appName}, ${appId})` : ""}`);
await run(gradle.command, [...gradle.args, ...gradleArgs], {
  cwd: android,
  env: { ...process.env, JAVA_HOME: javaHome, ANDROID_HOME: sdk },
});

const built = path.join(android, "app", "build", "outputs", "apk", flavor, profile, `app-${flavor}-${profile}.apk`);
const dist = path.join(android, "dist");
await fs.mkdir(dist, { recursive: true });
const file = player ? `${appName.replace(/[^A-Za-z0-9_-]+/g, "-")}.apk` : "asterune-bridge.apk";
const staged = path.join(dist, file);
await fs.copyFile(built, staged);
const size = (await fs.stat(staged)).size;
console.log(
  `[build-android] ${player ? appName : "Asterune Bridge"} (${profile}, ${abis.join(" + ")}) staged at ${staged} (${(size / 1048576).toFixed(1)} MiB)`,
);

if (install) {
  const adb = path.join(sdk, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb");
  await run(adb, ["install", "-r", staged]);
}
