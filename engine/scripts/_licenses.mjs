import path from "node:path";
import { run } from "./_run.mjs";

export const LICENSES_FILE = "asterune-licenses.txt";

const TRIPLES = {
  "windows-x86_64": "x86_64-pc-windows-msvc",
  "linux-x86_64": "x86_64-unknown-linux-gnu",
  "macos-aarch64": "aarch64-apple-darwin",
  "macos-x86_64": "x86_64-apple-darwin",
  web: "wasm32-unknown-unknown",
};

export async function writeLicenses({ repo, program, target, features, directory }) {
  const args = ["run", "-q", "-p", "asterune-release", "--", "licenses", path.join(repo, "crates", program)];
  args.push("--target", TRIPLES[target] ?? target, "--out", path.join(directory, LICENSES_FILE));
  if (features) args.push("--features", features.join(","));
  await run("cargo", args, { cwd: repo });
}
