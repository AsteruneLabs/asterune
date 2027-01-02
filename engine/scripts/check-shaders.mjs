import { fileURLToPath } from "node:url";
import { run } from "./_run.mjs";
import { linuxShaderCompiler } from "./_shader-compiler.mjs";

if (process.platform !== "linux" || process.arch !== "x64") {
  throw new Error("[check-shaders] runs on x86-64 Linux, where Microsoft publishes dxc as a program");
}
const repo = fileURLToPath(new URL("../..", import.meta.url));
const DXC = await linuxShaderCompiler({ repo });
await run(
  "cargo",
  ["test", "-p", "asterune-render", "--lib", "--features", "shader-check", "shader_check", "--", "--include-ignored"],
  { cwd: repo, env: { ...process.env, DXC } },
);
