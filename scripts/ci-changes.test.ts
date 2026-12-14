import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";

const script = NodePath.join(import.meta.dirname, "ci-changes.ts");

// Runs the script on the real workspace graph with `paths` as the changed files.
function jobsFor(...paths: string[]): Record<string, boolean> {
  const { GITHUB_OUTPUT: _, ...env } = process.env;
  const output = NodeChildProcess.execFileSync(process.execPath, [script, "--files"], {
    input: paths.join("\n"),
    encoding: "utf8",
    env,
  });
  return Object.fromEntries(
    [...output.matchAll(/^(\w+)=(true|false)$/gm)].map((match) => [match[1]!, match[2] === "true"]),
  );
}

const NONE = { js: false, packages: false, scripts: false, web: false, rust: false };
const ALL = { js: true, packages: true, scripts: true, web: true, rust: true };

NodeTest.it("docs-only changes skip every job", () => {
  NodeAssert.deepEqual(jobsFor("README.md", "docs/developer/testing.md", "AGENTS.md"), NONE);
});

NodeTest.it("a change to the Rust shell runs only the rust job", () => {
  NodeAssert.deepEqual(jobsFor("src-tauri/src/lib.rs"), { ...NONE, rust: true });
});

NodeTest.it("a change to apps/web alone skips package tests and Rust", () => {
  NodeAssert.deepEqual(jobsFor("apps/web/src/main.tsx"), { ...NONE, js: true, web: true });
});

NodeTest.it("a package nothing depends on runs only its own tests", () => {
  NodeAssert.deepEqual(jobsFor("oxlint-plugin-t3code/rules/no-sparkles-icon.ts"), {
    ...NONE,
    js: true,
    packages: true,
  });
});

NodeTest.it(
  "a package apps/web reaches through another package runs the web tests, not Rust",
  () => {
    // apps/web -> client-runtime -> provider-kiro.
    NodeAssert.deepEqual(jobsFor("packages/provider-kiro/src/client.ts"), {
      ...NONE,
      js: true,
      packages: true,
      web: true,
    });
  },
);

NodeTest.it("a package the tauri bridge depends on also runs the rust job", () => {
  NodeAssert.deepEqual(jobsFor("packages/contracts/src/index.ts"), {
    ...NONE,
    js: true,
    packages: true,
    web: true,
    rust: true,
  });
});

NodeTest.it("scripts/lib tests run with the package tests", () => {
  NodeAssert.deepEqual(jobsFor("scripts/lib/public-config.ts"), {
    ...NONE,
    js: true,
    packages: true,
  });
});

NodeTest.it("shared configs, the workflow and this script run everything", () => {
  for (const path of [
    "pnpm-lock.yaml",
    ".github/workflows/ci.yml",
    "scripts/ci-changes.ts",
    "vite.config.ts",
  ]) {
    NodeAssert.deepEqual(jobsFor(path), ALL, path);
  }
});

NodeTest.it("an unknown path runs everything", () => {
  NodeAssert.deepEqual(jobsFor("some-new-dir/file.txt"), ALL);
});

NodeTest.it("no changed files runs everything", () => {
  NodeAssert.deepEqual(jobsFor(), ALL);
});
