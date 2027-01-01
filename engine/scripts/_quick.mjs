import path from "node:path";
import { capture, run } from "./_run.mjs";

const PACKAGES = ["asterune-player", "asterune-server", "asterune-studio", "asterune-release"];

// Debug assertions select the compact script bindings, which compile much faster.
export const quickCargoArgs = ["--release", ...["asterune-luau", "asterune-scripting"].flatMap((name) => [
  "--config",
  `profile.release.package.${name}.debug-assertions=true`,
])];

// One Cargo run unifies features, so the programs share every engine crate.
export async function buildQuickPrograms(repo) {
  await run("cargo", ["build", ...quickCargoArgs, ...PACKAGES.flatMap((name) => ["-p", name])], { cwd: repo });
}

export function releaseTool({ repo, quick, args }) {
  if (!quick) {
    return capture("cargo", ["run", "-q", "-p", "asterune-release", "--", ...args], { cwd: repo });
  }
  const program = process.platform === "win32" ? "asterune-release.exe" : "asterune-release";
  return capture(path.join(repo, "target", "release", program), args, { cwd: repo });
}
