import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";

import {
  PLATFORMS,
  platformBinaryPath,
  platformPackageName,
} from "../npm/not3code/lib/platforms.js";
import { assemble, binaryFileName, distTag, npmVersion } from "./assemble-npm.ts";

const script = NodePath.join(import.meta.dirname, "assemble-npm.ts");

const scratchDirs: string[] = [];
const scratch = () => {
  const dir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "assemble-npm-"));
  scratchDirs.push(dir);
  return dir;
};
NodeTest.afterEach(() => {
  for (const dir of scratchDirs.splice(0)) NodeFS.rmSync(dir, { recursive: true, force: true });
});

/** A binaries directory as the release lays it out, each file holding its own name. */
function fakeBinaries(): string {
  const dir = scratch();
  for (const platform of PLATFORMS) {
    NodeFS.writeFileSync(NodePath.join(dir, binaryFileName(platform)), binaryFileName(platform));
  }
  return dir;
}

const readJson = (file: string) => JSON.parse(NodeFS.readFileSync(file, "utf8"));

NodeTest.test("npmVersion strips the tag's v and rejects anything that is not semver", () => {
  NodeAssert.equal(npmVersion("v0.1.3"), "0.1.3");
  NodeAssert.equal(npmVersion("1.2.0-rc.1"), "1.2.0-rc.1");
  NodeAssert.throws(() => npmVersion("v1.2"), /not a release version/);
  NodeAssert.throws(() => npmVersion("main"), /not a release version/);
});

NodeTest.test("prereleases publish under next, releases under latest", () => {
  NodeAssert.equal(distTag("0.1.3"), "latest");
  NodeAssert.equal(distTag("0.2.0-beta.1"), "next");
});

NodeTest.test("assemble builds one platform package per target and the launcher last", () => {
  const out = scratch();
  const packages = assemble({ binaries: fakeBinaries(), version: "v0.4.0", out });

  NodeAssert.deepEqual(
    packages.map((pkg) => pkg.name),
    [...PLATFORMS.map(platformPackageName), "@not3code/not3"],
  );
  for (const platform of PLATFORMS) {
    const pkg = packages.find((p) => p.name === platformPackageName(platform))!;
    const manifest = readJson(NodePath.join(pkg.dir, "package.json"));
    NodeAssert.equal(manifest.version, "0.4.0");
    NodeAssert.deepEqual(manifest.os, [platform.os]);
    NodeAssert.deepEqual(manifest.cpu, [platform.cpu]);
    NodeAssert.equal(manifest.license, "MIT");
    NodeAssert.equal(manifest.repository.url, "git+https://github.com/HernandoR/not3-rs.git");
    const binary = NodePath.join(pkg.dir, platformBinaryPath(platform));
    NodeAssert.equal(NodeFS.readFileSync(binary, "utf8"), binaryFileName(platform));
    NodeAssert.equal(NodeFS.statSync(binary).mode & 0o111, 0o111);
    NodeAssert.ok(NodeFS.existsSync(NodePath.join(pkg.dir, "LICENSE")));
  }

  const main = readJson(NodePath.join(out, "not3code-not3", "package.json"));
  NodeAssert.equal(main.version, "0.4.0");
  NodeAssert.equal(main.repository.url, "git+https://github.com/HernandoR/not3-rs.git");
  NodeAssert.deepEqual(main.bin, { not3code: "bin/not3code.js" });
  NodeAssert.deepEqual(
    main.optionalDependencies,
    Object.fromEntries(PLATFORMS.map((p) => [platformPackageName(p), "0.4.0"])),
  );
  NodeAssert.equal(main.dependencies, undefined);
  for (const file of ["bin/not3code.js", "lib/platforms.js", "README.md", "LICENSE.md"]) {
    NodeAssert.ok(NodeFS.existsSync(NodePath.join(out, "not3code-not3", file)), file);
  }

  const order = readJson(NodePath.join(out, "packages.json"));
  NodeAssert.equal(order.version, "0.4.0");
  NodeAssert.equal(order.distTag, "latest");
  NodeAssert.equal(order.packages.at(-1).name, "@not3code/not3");
  NodeAssert.equal(order.packages.at(-1).dir, "not3code-not3");
});

NodeTest.test(
  "--target limits the platform packages, the launcher still lists every platform",
  () => {
    const out = scratch();
    const packages = assemble({
      binaries: fakeBinaries(),
      version: "0.4.0-rc.2",
      out,
      targets: ["x86_64-unknown-linux-musl"],
    });
    NodeAssert.deepEqual(
      packages.map((pkg) => pkg.name),
      ["@not3code/not3-linux-x64", "@not3code/not3"],
    );
    NodeAssert.equal(
      Object.keys(
        readJson(NodePath.join(out, "not3code-not3", "package.json")).optionalDependencies,
      ).length,
      PLATFORMS.length,
    );
    NodeAssert.equal(readJson(NodePath.join(out, "packages.json")).distTag, "next");
  },
);

NodeTest.test("assemble refuses a missing binary or an unknown target", () => {
  const binaries = fakeBinaries();
  NodeFS.rmSync(NodePath.join(binaries, "ferrum-x86_64-pc-windows-msvc.exe"));
  NodeAssert.throws(
    () => assemble({ binaries, version: "0.4.0", out: scratch() }),
    /missing .*windows-msvc\.exe/,
  );
  NodeAssert.throws(
    () =>
      assemble({
        binaries,
        version: "0.4.0",
        out: scratch(),
        targets: ["x86_64-unknown-linux-gnu"],
      }),
    /unknown target x86_64-unknown-linux-gnu/,
  );
});

NodeTest.test("the CLI packs tarballs that keep the binary executable", () => {
  const out = scratch();
  const run = NodeChildProcess.spawnSync(
    process.execPath,
    [
      script,
      "--binaries",
      fakeBinaries(),
      "--version",
      "v0.4.0",
      "--out",
      out,
      "--target",
      "aarch64-apple-darwin",
      "--pack",
    ],
    { encoding: "utf8" },
  );
  NodeAssert.equal(run.status, 0, run.stderr);
  const order = readJson(NodePath.join(out, "packages.json"));
  NodeAssert.deepEqual(
    order.packages.map((pkg: { tarball: string }) => pkg.tarball),
    ["not3code-not3-darwin-arm64-0.4.0.tgz", "not3code-not3-0.4.0.tgz"],
  );
  const listing = NodeChildProcess.execFileSync(
    "tar",
    ["-tvzf", NodePath.join(out, order.packages[0].tarball)],
    {
      encoding: "utf8",
    },
  );
  NodeAssert.match(listing, /^-rwxr-xr-x .* package\/bin\/not3code-server$/m);
});
