import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";

import {
  PLATFORMS,
  findPlatform,
  platformPackageName,
  resolveBinary,
} from "../npm/not3code/lib/platforms.js";

const launcher = NodePath.join(import.meta.dirname, "..", "npm", "not3code", "bin", "not3code.js");

/** A scratch node_modules with the launcher and, given a script, a fake binary for this host. */
function install(binaryScript?: string): { root: string; bin: string } {
  const root = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "not3code-launcher-"));
  const main = NodePath.join(root, "node_modules", "@not3code", "not3");
  NodeFS.cpSync(NodePath.dirname(NodePath.dirname(launcher)), main, { recursive: true });
  if (binaryScript !== undefined) {
    const pkg = NodePath.join(root, "node_modules", platformPackageName(host!));
    NodeFS.mkdirSync(NodePath.join(pkg, "bin"), { recursive: true });
    NodeFS.writeFileSync(NodePath.join(pkg, "package.json"), "{}");
    NodeFS.writeFileSync(NodePath.join(pkg, "bin", "not3code-server"), binaryScript, {
      mode: 0o755,
    });
  }
  return { root, bin: NodePath.join(main, "bin", "not3code.js") };
}

// The tests run the launcher on this host, which reads the host from `process` too.
// oxlint-disable-next-line t3code/no-global-process-runtime
const host = findPlatform(process.platform, process.arch);
const shellHost =
  !host || host.os === "win32" ? "needs a POSIX host with a not3code package" : false;

const scratchRoots: string[] = [];
NodeTest.afterEach(() => {
  for (const root of scratchRoots.splice(0)) NodeFS.rmSync(root, { recursive: true, force: true });
});
const scratch = (binaryScript?: string) => {
  const installed = install(binaryScript);
  scratchRoots.push(installed.root);
  return installed.bin;
};

NodeTest.test("each platform maps to a distinct package, one per release target", () => {
  const names = PLATFORMS.map(platformPackageName);
  NodeAssert.equal(new Set(names).size, PLATFORMS.length);
  for (const name of names) NodeAssert.match(name, /^@not3code\/not3-[a-z0-9]+-[a-z0-9]+$/);
  for (const platform of PLATFORMS.filter((p) => p.os === "linux")) {
    NodeAssert.match(
      platform.target,
      /-linux-musl$/,
      "Linux packages must ship the static musl build",
    );
  }
});

NodeTest.test("findPlatform matches Node's platform and arch names", () => {
  NodeAssert.equal(findPlatform("darwin", "arm64")?.target, "aarch64-apple-darwin");
  NodeAssert.equal(findPlatform("linux", "x64")?.target, "x86_64-unknown-linux-musl");
  NodeAssert.equal(findPlatform("win32", "x64")?.target, "x86_64-pc-windows-msvc");
  NodeAssert.equal(findPlatform("win32", "arm64"), undefined);
  NodeAssert.equal(findPlatform("freebsd", "x64"), undefined);
});

NodeTest.test("resolveBinary returns the binary inside the installed platform package", () => {
  const resolve = (id: string) => {
    NodeAssert.equal(id, "@not3code/not3-linux-arm64/package.json");
    return "/opt/node_modules/@not3code/not3-linux-arm64/package.json";
  };
  NodeAssert.deepEqual(resolveBinary("linux", "arm64", resolve), {
    ok: true,
    binary: "/opt/node_modules/@not3code/not3-linux-arm64/bin/not3code-server",
  });
  const windows = resolveBinary(
    "win32",
    "x64",
    () => "C:\\n\\@not3code\\not3-win32-x64\\package.json",
  );
  NodeAssert.deepEqual(windows, {
    ok: true,
    binary: "C:\\n\\@not3code\\not3-win32-x64\\bin/not3code-server.exe",
  });
});

NodeTest.test("resolveBinary lists the supported platforms for an unknown platform", () => {
  const result = resolveBinary("aix", "ppc64", () => NodeAssert.fail("must not resolve"));
  NodeAssert.equal(result.ok, false);
  if (result.ok) return;
  NodeAssert.match(result.message, /does not support aix-ppc64/);
  for (const platform of PLATFORMS)
    NodeAssert.ok(result.message.includes(platformPackageName(platform)));
});

NodeTest.test("resolveBinary explains a missing optional dependency", () => {
  const result = resolveBinary("darwin", "x64", () => {
    throw new Error("Cannot find module");
  });
  NodeAssert.equal(result.ok, false);
  if (result.ok) return;
  NodeAssert.match(result.message, /could not find @not3code\/not3-darwin-x64/);
  NodeAssert.match(result.message, /--omit=optional/);
});

NodeTest.test(
  "the launcher forwards arguments, stdout and the exit code to the binary",
  { skip: shellHost },
  () => {
    const bin = scratch('#!/bin/sh\necho "args:$*"\nexit 7\n');
    const run = NodeChildProcess.spawnSync(process.execPath, [bin, "--a", "b c"], {
      encoding: "utf8",
    });
    NodeAssert.equal(run.stdout, "args:--a b c\n");
    NodeAssert.equal(run.status, 7);
  },
);

NodeTest.test(
  "the launcher re-raises the signal that ended the binary",
  { skip: shellHost },
  () => {
    const bin = scratch("#!/bin/sh\nkill -TERM $$\n");
    const run = NodeChildProcess.spawnSync(process.execPath, [bin]);
    NodeAssert.equal(run.signal, "SIGTERM");
  },
);

NodeTest.test(
  "the launcher fails with the platform list when no binary is installed",
  { skip: !host },
  () => {
    const run = NodeChildProcess.spawnSync(process.execPath, [scratch()], { encoding: "utf8" });
    NodeAssert.equal(run.status, 1);
    NodeAssert.match(run.stderr, new RegExp(platformPackageName(host!)));
    NodeAssert.match(run.stderr, /@not3code\/not3-win32-x64/);
  },
);
