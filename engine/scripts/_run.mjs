import { spawn } from "node:child_process";
import os from "node:os";
import path from "node:path";

export function run(command, args, options = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      cwd: options.cwd,
      env: options.env ?? process.env,
      stdio: "inherit",
    });

    child.on("error", reject);
    child.on("exit", (code, signal) => {
      if (code === 0) {
        resolve();
        return;
      }

      reject(
        new Error(
          `${command} ${args.join(" ")} failed with ${
            signal ? `signal ${signal}` : `exit code ${code}`
          }`,
        ),
      );
    });
  });
}

export function capture(command, args, options = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, {
      cwd: options.cwd,
      env: options.env ?? process.env,
      stdio: ["ignore", "pipe", "inherit"],
    });
    let output = "";
    child.stdout.on("data", (chunk) => {
      output += chunk;
    });
    child.on("error", reject);
    child.on("exit", (code, signal) => {
      if (code === 0) {
        resolve(output);
        return;
      }
      reject(
        new Error(
          `${command} ${args.join(" ")} failed with ${signal ? `signal ${signal}` : `exit code ${code}`}`,
        ),
      );
    });
  });
}

export function hideLocalPaths(env, repo) {
  const cargoHome = env.CARGO_HOME ?? path.join(os.homedir(), ".cargo");
  const hidden = [
    [repo, "/asterune"],
    [cargoHome, "/cargo"],
    [os.homedir(), "/home"],
  ];
  const remaps = hidden.map(([from, to]) => `--remap-path-prefix=${from}=${to}`);
  env.RUSTFLAGS = [env.RUSTFLAGS, ...remaps].filter(Boolean).join(" ");
  if (process.platform !== "win32") {
    const maps = hidden.map(([from, to]) => `-ffile-prefix-map=${from}=${to}`).join(" ");
    env.CFLAGS = [env.CFLAGS, maps].filter(Boolean).join(" ");
    env.CXXFLAGS = [env.CXXFLAGS, maps].filter(Boolean).join(" ");
  }
}
