import { fileURLToPath } from "node:url";
import { run } from "./_run.mjs";

const repo = fileURLToPath(new URL("../..", import.meta.url));

await run(
  "cargo",
  ["check", "--workspace"],
  { cwd: repo },
);
