// Decides which CI jobs a pull request needs, from the files it changes.
//
// Prints, and appends to $GITHUB_OUTPUT when set, one `<job>=true|false` line per job:
//
//   js        typecheck and lint (the `js` job in .github/workflows/ci.yml)
//   packages  the tests of every workspace package except apps/web (`pnpm run test:packages`)
//   scripts   the tests of scripts/ (`pnpm run test:scripts`)
//   web       apps/web's unit and WebKit browser tests (`web-tests`, `web-browser-tests-webkit`)
//   rust      the Ferrum sidecar, fmt, clippy and Rust tests (`rust`)
//
// A changed file inside a workspace package marks that package and, through the workspace
// dependency graph (the `workspace:` entries of each package.json), every package that depends on
// it, directly or not. apps/web is affected when it or one of its workspace dependencies changed;
// the Rust shell when packages/tauri-bridge (which src-tauri embeds) or one of its dependencies did.
//
// A job is skipped only when every changed file is known not to affect it: an unknown path runs
// everything. Pushes to main, manual runs, and a pull request whose file list is empty or at
// GitHub's 3000-file maximum run everything.
//
// Usage in CI: node scripts/ci-changes.ts (reads EVENT, PULL_REQUEST and REPOSITORY, and calls
// `gh api`). Locally: git diff --name-only origin/main... | node scripts/ci-changes.ts --files
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";

const repoRoot = NodePath.resolve(import.meta.dirname, "..");

const JOBS = ["js", "packages", "scripts", "web", "rust"] as const;
type Job = (typeof JOBS)[number];

const WEB_PACKAGE = "@t3tools/web";
const BRIDGE_PACKAGE = "@t3tools/tauri-bridge";
// The pull request files endpoint lists at most 3000 files.
const MAX_LISTED_FILES = 3000;

// Paths that change what every job runs: the workflow, this script, the toolchain setup, the
// dependency install and the configs every package's tests and typecheck read.
const ALL_JOBS = [
  ".github/workflows/ci.yml",
  "scripts/ci-changes.ts",
  "scripts/setup-ubuntu.sh",
  "justfile",
  "package.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
  "patches/",
  "tsconfig.base.json",
  "tsconfig.effect.json",
  "vite.config.ts",
];

// Paths no CI job reads. Top-level Markdown counts too (see `jobsFor`).
const NO_JOB = [
  "docs/",
  "LICENSE.md",
  ".gitignore",
  ".gitattributes",
  ".github/workflows/release.yml",
  ".github/workflows/release-cache.yml",
];

// Paths outside the workspace packages that only some jobs read, most specific first.
// A trailing `/` matches everything under the directory.
const ONLY: [string, Job[]][] = [
  ["src-tauri/", ["rust"]],
  // build-ferrum.ts builds the sidecar in the rust job and has its own tests.
  ["scripts/build-ferrum.ts", ["rust", "scripts", "js"]],
  // `pnpm run test:packages` runs scripts/lib's tests; `test:scripts` only scripts/*.test.ts.
  ["scripts/lib/", ["packages", "js"]],
  ["scripts/", ["scripts", "js"]],
  // assemble-npm.test.ts and npm-launcher.test.ts import the launcher.
  ["npm/", ["scripts", "js"]],
  // build-ferrum.test.ts reads the pin's format; the rust job builds what it names.
  ["ferrum.pin.toml", ["rust", "scripts"]],
  // toolchain.test.ts checks rust-toolchain.toml and mise.toml agree.
  ["rust-toolchain.toml", ["rust", "scripts"]],
  ["mise.toml", ["scripts"]],
  // apps/web loads the libghostty-vt build.
  ["native/", ["web"]],
  // Lint configs: tauri-bridge's eslint, Prettier and ast-grep gates, the root tsconfig.
  ["eslint.config.js", ["js"]],
  ["prettier.config.js", ["js"]],
  ["sgconfig.yml", ["js"]],
  [".ast-grep/", ["js"]],
  ["knip.json", []],
  ["tsconfig.json", ["js"]],
];

interface Workspace {
  name: string;
  dir: string;
  dependencies: string[];
}

function matches(path: string, pattern: string): boolean {
  return pattern.endsWith("/") ? path.startsWith(pattern) : path === pattern;
}

// The workspace packages named by pnpm-workspace.yaml's `packages:` list (`dir` or `dir/*`).
export function readWorkspaces(root: string = repoRoot): Workspace[] {
  const yaml = NodeFS.readFileSync(NodePath.join(root, "pnpm-workspace.yaml"), "utf8");
  const list = /^packages:\n((?:[ \t]+-[^\n]*\n)+)/m.exec(yaml)?.[1] ?? "";
  const patterns = [...list.matchAll(/-\s*["']?([^"'\n]+?)["']?\s*$/gm)].map((match) => match[1]!);
  const dirs = patterns.flatMap((pattern) => {
    if (!pattern.endsWith("/*")) return [pattern];
    const parent = pattern.slice(0, -2);
    const entries = NodeFS.readdirSync(NodePath.join(root, parent), { withFileTypes: true });
    return entries.filter((entry) => entry.isDirectory()).map((entry) => `${parent}/${entry.name}`);
  });
  return dirs
    .filter((dir) => NodeFS.existsSync(NodePath.join(root, dir, "package.json")))
    .map((dir) => {
      const manifest = JSON.parse(
        NodeFS.readFileSync(NodePath.join(root, dir, "package.json"), "utf8"),
      );
      const fields = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
      ];
      const dependencies = fields.flatMap((field) =>
        Object.entries((manifest[field] ?? {}) as Record<string, string>)
          .filter(([, version]) => String(version).startsWith("workspace:"))
          .map(([name]) => name),
      );
      return { name: manifest.name as string, dir, dependencies };
    });
}

// The changed packages and every package that depends on one of them, directly or not.
export function affectedPackages(workspaces: Workspace[], changed: Iterable<string>): Set<string> {
  const dependents = new Map<string, string[]>();
  for (const workspace of workspaces) {
    for (const dependency of workspace.dependencies) {
      dependents.set(dependency, [...(dependents.get(dependency) ?? []), workspace.name]);
    }
  }
  const affected = new Set<string>();
  const pending = [...changed];
  while (pending.length > 0) {
    const name = pending.pop()!;
    if (affected.has(name)) continue;
    affected.add(name);
    pending.push(...(dependents.get(name) ?? []));
  }
  return affected;
}

// The jobs a change to `path` needs when it is not inside a workspace package.
function jobsFor(path: string): readonly Job[] {
  if (ALL_JOBS.some((pattern) => matches(path, pattern))) return JOBS;
  if (NO_JOB.some((pattern) => matches(path, pattern))) return [];
  if (!path.includes("/") && path.endsWith(".md")) return [];
  return ONLY.find(([pattern]) => matches(path, pattern))?.[1] ?? JOBS;
}

export function classify(
  paths: string[] | null,
  workspaces: Workspace[] = readWorkspaces(),
): Record<Job, boolean> {
  const needed = new Set<Job>(paths === null ? JOBS : []);
  const changedPackages = new Set<string>();
  // The longest directory first, so a nested package wins over its parent.
  const byDepth = [...workspaces].sort((a, b) => b.dir.length - a.dir.length);
  for (const path of paths ?? []) {
    const owner = byDepth.find((ws) => path.startsWith(`${ws.dir}/`));
    if (owner) changedPackages.add(owner.name);
    else for (const job of jobsFor(path)) needed.add(job);
  }
  for (const name of affectedPackages(workspaces, changedPackages)) {
    needed.add("js");
    needed.add(name === WEB_PACKAGE ? "web" : "packages");
    if (name === BRIDGE_PACKAGE) needed.add("rust");
  }
  return Object.fromEntries(JOBS.map((job) => [job, needed.has(job)])) as Record<Job, boolean>;
}

// The changed paths (both sides of a rename), or null to run everything.
function changedFiles(): string[] | null {
  const { EVENT, PULL_REQUEST, REPOSITORY } = process.env;
  if (EVENT !== "pull_request") {
    console.log(`Event ${JSON.stringify(EVENT)}: running everything.`);
    return null;
  }
  const output = NodeChildProcess.execFileSync(
    "gh",
    [
      "api",
      `repos/${REPOSITORY}/pulls/${PULL_REQUEST}/files`,
      "--paginate",
      "--jq",
      ".[] | .filename, (.previous_filename // empty)",
    ],
    { encoding: "utf8" },
  );
  const paths = [...new Set(output.split("\n").filter(Boolean))];
  if (paths.length === 0 || paths.length >= MAX_LISTED_FILES) {
    console.log(`The pull request lists ${paths.length} files: running everything.`);
    return null;
  }
  return paths;
}

function main() {
  const fromStdin = process.argv.includes("--files");
  const paths = fromStdin
    ? NodeFS.readFileSync(0, "utf8")
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
    : changedFiles();
  if (paths) console.log(["Changed files:", ...paths].join("\n  "));
  const result = classify(paths && paths.length > 0 ? paths : null);
  const lines = JOBS.map((job) => `${job}=${result[job]}`);
  console.log(lines.join("\n"));
  if (process.env.GITHUB_OUTPUT) {
    NodeFS.appendFileSync(process.env.GITHUB_OUTPUT, lines.map((line) => `${line}\n`).join(""));
  }
}

if (
  process.argv[1] &&
  NodePath.resolve(process.argv[1]) === NodePath.resolve(import.meta.filename)
) {
  main();
}
