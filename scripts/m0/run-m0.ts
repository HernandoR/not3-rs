import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";

// Prepares a browser run of the copied UI against Ferrum serving the static build.
// It never starts Ferrum: the person running it does, then reports what they see.

const repoRoot = NodePath.resolve(import.meta.dirname, "..", "..");

function ferrumBinaryPath(): string {
  const triple = NodeChildProcess.execFileSync("rustc", ["--print", "host-tuple"], {
    encoding: "utf8",
  }).trim();
  const extension = triple.includes("windows") ? ".exe" : "";
  return NodePath.join(repoRoot, "src-tauri", "binaries", `ferrum-${triple}${extension}`);
}

function shellQuote(value: string): string {
  return /^[\w@%+=:,./-]+$/.test(value) ? value : `'${value.replaceAll("'", `'\\''`)}'`;
}

const { values } = NodeUtil.parseArgs({
  options: {
    "print-only": { type: "boolean", default: false },
    "base-dir": { type: "string" },
  },
});

if (!values["print-only"]) {
  const build = NodeChildProcess.spawnSync("pnpm", ["--filter", "@t3tools/web", "build"], {
    cwd: repoRoot,
    stdio: "inherit",
  });
  if (build.status !== 0) {
    process.exit(build.status ?? 1);
  }
}

const staticDir = NodePath.join(repoRoot, "apps", "web", "dist");
const baseDir =
  values["base-dir"] !== undefined
    ? NodePath.resolve(values["base-dir"])
    : NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "not3-m0-"));
const secret = NodeCrypto.randomBytes(24).toString("base64url");
const binary = ferrumBinaryPath();

if (!values["print-only"] && !NodeFS.existsSync(binary)) {
  console.error(`Ferrum binary not found at ${binary}. Run: pnpm run ferrum:build`);
  process.exit(1);
}

console.log(
  [
    "",
    "Run this in a separate terminal (Ferrum serves the UI at http://127.0.0.1:3773 by default):",
    "",
    `  T3CODE_BOOTSTRAP_CREDENTIAL=${shellQuote(secret)} ${shellQuote(binary)} --static-dir ${shellQuote(staticDir)} --base-dir ${shellQuote(baseDir)} --mode web`,
    "",
    "Then open the printed URL in a browser and enter this secret on the pairing screen:",
    "",
    `  ${secret}`,
    "",
    `Scratch home: ${baseDir}`,
    "The secret is accepted for 24 hours after Ferrum starts.",
    "Work through scripts/m0/core-flows.md and record gaps in docs/developer/m0-gap-list.md.",
    "",
  ].join("\n"),
);
