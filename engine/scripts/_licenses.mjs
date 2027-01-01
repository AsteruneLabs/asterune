import path from "node:path";
import { releaseTool } from "./_quick.mjs";

export const LICENSES_FILE = "asterune-licenses.txt";

const TRIPLES = {
  "windows-x86_64": "x86_64-pc-windows-msvc",
  "linux-x86_64": "x86_64-unknown-linux-gnu",
  "macos-aarch64": "aarch64-apple-darwin",
  "macos-x86_64": "x86_64-apple-darwin",
  web: "wasm32-unknown-unknown",
};

export async function writeLicenses({ repo, program, target, features, directory, quick = false }) {
  const args = ["licenses", path.join(repo, "crates", program)];
  args.push("--target", TRIPLES[target] ?? target, "--out", path.join(directory, LICENSES_FILE));
  if (features) args.push("--features", features.join(","));
  await releaseTool({ repo, quick, args });
}
