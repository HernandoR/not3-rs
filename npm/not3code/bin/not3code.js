#!/usr/bin/env node
// Runs the Not3 Code server (Ferrum) from the platform package npm installed for this machine.
// Arguments, stdio, the exit code and termination signals pass straight through.
import * as NodeChildProcess from "node:child_process";
import * as NodeModule from "node:module";

import { resolveBinary } from "../lib/platforms.js";

const require = NodeModule.createRequire(import.meta.url);
// The launcher is dependency-free plain Node, so it reads the host from `process` directly.
// oxlint-disable-next-line t3code/no-global-process-runtime
const found = resolveBinary(process.platform, process.arch, (id) => require.resolve(id));
if (!found.ok) {
  console.error(found.message);
  process.exit(1);
}

const child = NodeChildProcess.spawn(found.binary, process.argv.slice(2), { stdio: "inherit" });

const forwarded = ["SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGBREAK"];
const forward = (signal) => {
  if (child.exitCode === null && child.signalCode === null) child.kill(signal);
};
for (const signal of forwarded) {
  try {
    process.on(signal, forward);
  } catch {
    // Not every signal exists on every platform (SIGBREAK is Windows-only).
  }
}

child.on("error", (error) => {
  console.error(`not3code: could not start ${found.binary}: ${error.message}`);
  process.exit(1);
});

child.on("exit", (code, signal) => {
  if (signal) {
    // Die the same way the server did, so a parent sees the signal and not an exit code.
    for (const name of forwarded) process.removeAllListeners(name);
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code ?? 1);
});
