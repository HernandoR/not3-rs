// Builds the `@not3code/not3-<os>-<cpu>` binary packages and the `@not3code/not3` launcher from binaries
// named `ferrum-<triple>[.exe]`. Usage and the publish flow: docs/developer/npm-release.md.
//   node scripts/assemble-npm.ts --binaries <dir> --version <vX.Y.Z> --out <dir> [--target <t>]... [--pack]
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeUtil from "node:util";

import {
  PLATFORMS,
  type Platform,
  platformBinaryPath,
  platformPackageName,
} from "../npm/not3code/lib/platforms.js";

const repoRoot = NodePath.resolve(import.meta.dirname, "..");
const templates = NodePath.join(repoRoot, "npm");

export const MAIN_PACKAGE = "@not3code/not3";
/** The command it installs. Not `not3`, which is the desktop app's folder launcher. */
export const MAIN_BIN = "not3code";
const REPOSITORY = { type: "git", url: "git+https://github.com/HernandoR/not3-rs.git" };
const LICENSE = "MIT";
const VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

export interface AssembledPackage {
  name: string;
  dir: string;
  tarball?: string;
}

export interface AssembleOptions {
  binaries: string;
  version: string;
  out: string;
  targets?: ReadonlyArray<string>;
  pack?: boolean;
}

/** `v1.2.3` or `1.2.3` → `1.2.3`; anything that is not a semver version throws. */
export function npmVersion(tag: string): string {
  const version = tag.startsWith("v") ? tag.slice(1) : tag;
  if (!VERSION.test(version))
    throw new Error(`"${tag}" is not a release version (vX.Y.Z or vX.Y.Z-pre)`);
  return version;
}

/** A prerelease (a version with a `-`) goes to `next`, so `npx @not3code/not3` keeps the stable one. */
export const distTag = (version: string): string => (version.includes("-") ? "next" : "latest");

export const binaryFileName = (platform: Platform): string =>
  `ferrum-${platform.target}${platform.os === "win32" ? ".exe" : ""}`;

const dirName = (name: string) => name.replace(/^@/, "").replace("/", "-");

const writeJson = (file: string, value: unknown) =>
  NodeFS.writeFileSync(file, `${JSON.stringify(value, null, 2)}\n`);

function platformPackage(
  platform: Platform,
  version: string,
  binaries: string,
  out: string,
): AssembledPackage {
  const name = platformPackageName(platform);
  const source = NodePath.join(binaries, binaryFileName(platform));
  if (!NodeFS.existsSync(source)) throw new Error(`missing ${source} for ${name}`);

  const dir = NodePath.join(out, dirName(name));
  const binary = NodePath.join(dir, platformBinaryPath(platform));
  NodeFS.mkdirSync(NodePath.dirname(binary), { recursive: true });
  NodeFS.copyFileSync(source, binary);
  NodeFS.chmodSync(binary, 0o755);
  NodeFS.copyFileSync(
    NodePath.join(templates, "platform", "LICENSE"),
    NodePath.join(dir, "LICENSE"),
  );
  const readme = NodeFS.readFileSync(NodePath.join(templates, "platform", "README.md"), "utf8")
    .replaceAll("{{name}}", name)
    .replaceAll("{{os}}", platform.os)
    .replaceAll("{{cpu}}", platform.cpu)
    .replaceAll("{{target}}", platform.target);
  NodeFS.writeFileSync(NodePath.join(dir, "README.md"), readme);
  writeJson(NodePath.join(dir, "package.json"), {
    name,
    version,
    description: `The Not3 Code server (Ferrum) binary for ${platform.os}-${platform.cpu}. Install @not3code/not3 instead.`,
    license: LICENSE,
    repository: REPOSITORY,
    os: [platform.os],
    cpu: [platform.cpu],
    files: [platformBinaryPath(platform)],
  });
  return { name, dir };
}

function mainPackage(version: string, out: string): AssembledPackage {
  const dir = NodePath.join(out, dirName(MAIN_PACKAGE));
  NodeFS.cpSync(NodePath.join(templates, "not3code"), dir, { recursive: true });
  NodeFS.chmodSync(NodePath.join(dir, "bin", "not3code.js"), 0o755);
  NodeFS.copyFileSync(NodePath.join(repoRoot, "LICENSE.md"), NodePath.join(dir, "LICENSE.md"));
  writeJson(NodePath.join(dir, "package.json"), {
    name: MAIN_PACKAGE,
    version,
    description: "Run the Not3 Code server on any machine: npx @not3code/not3",
    keywords: ["not3", "t3code", "agent", "server"],
    homepage: "https://github.com/HernandoR/not3-rs",
    license: LICENSE,
    repository: REPOSITORY,
    type: "module",
    bin: { [MAIN_BIN]: "bin/not3code.js" },
    files: ["bin", "lib"],
    engines: { node: ">=18" },
    optionalDependencies: Object.fromEntries(
      PLATFORMS.map((p) => [platformPackageName(p), version]),
    ),
  });
  return { name: MAIN_PACKAGE, dir };
}

function pack(dir: string, out: string): string {
  const result = NodeChildProcess.execFileSync(
    "npm",
    ["pack", "--json", "--pack-destination", out],
    {
      cwd: dir,
      encoding: "utf8",
    },
  );
  const [{ filename }] = JSON.parse(result) as Array<{ filename: string }>;
  return NodePath.join(out, filename);
}

export function assemble(options: AssembleOptions): AssembledPackage[] {
  const version = npmVersion(options.version);
  const wanted = options.targets?.length ? options.targets : PLATFORMS.map((p) => p.target);
  const unknown = wanted.filter((target) => !PLATFORMS.some((p) => p.target === target));
  if (unknown.length) {
    throw new Error(
      `unknown target ${unknown.join(", ")}; known: ${PLATFORMS.map((p) => p.target).join(", ")}`,
    );
  }

  const out = NodePath.resolve(options.out);
  NodeFS.rmSync(out, { recursive: true, force: true });
  NodeFS.mkdirSync(out, { recursive: true });

  const packages = [
    ...PLATFORMS.filter((p) => wanted.includes(p.target)).map((p) =>
      platformPackage(p, version, options.binaries, out),
    ),
    mainPackage(version, out),
  ];
  if (options.pack) {
    for (const pkg of packages) pkg.tarball = pack(pkg.dir, out);
  }
  writeJson(NodePath.join(out, "packages.json"), {
    version,
    distTag: distTag(version),
    packages: packages.map((pkg) => ({
      ...pkg,
      dir: NodePath.relative(out, pkg.dir),
      tarball: pkg.tarball && NodePath.relative(out, pkg.tarball),
    })),
  });
  return packages;
}

function main() {
  const { values } = NodeUtil.parseArgs({
    options: {
      binaries: { type: "string" },
      version: { type: "string" },
      out: { type: "string" },
      target: { type: "string", multiple: true },
      pack: { type: "boolean" },
    },
  });
  if (!values.binaries || !values.version || !values.out) {
    console.error(
      "usage: assemble-npm.ts --binaries <dir> --version <vX.Y.Z> --out <dir> [--target <triple>]... [--pack]",
    );
    process.exit(2);
  }
  try {
    const packages = assemble({
      binaries: values.binaries,
      version: values.version,
      out: values.out,
      targets: values.target,
      pack: values.pack,
    });
    for (const pkg of packages) console.log(`${pkg.name}  ${pkg.tarball ?? pkg.dir}`);
  } catch (error) {
    console.error(`assemble-npm: ${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}

if (import.meta.main) main();
