import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";
import * as NodeZlib from "node:zlib";

const root = NodePath.resolve(import.meta.dirname, "..");
const config = JSON.parse(
  NodeFS.readFileSync(NodePath.join(root, "src-tauri/tauri.conf.json"), "utf8"),
);
const mac = "aarch64-apple-darwin";
const contents = Buffer.from("signed app".repeat(4096));
const original = NodeZlib.gzipSync(contents, { level: 0 });

function fixture(t: NodeTest.TestContext, target = mac) {
  const dir = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "release-desktop-"));
  t.after(() => NodeFS.rmSync(dir, { recursive: true, force: true }));
  const log = NodePath.join(dir, "calls");
  const archive = NodePath.join(
    dir,
    target,
    "release/bundle/macos",
    config.productName + ".app.tar.gz",
  );
  NodeFS.mkdirSync(NodePath.dirname(archive), { recursive: true });
  NodeFS.writeFileSync(archive, original);
  NodeFS.writeFileSync(archive + ".sig", "original signature");
  NodeFS.writeFileSync(
    NodePath.join(dir, "pnpm"),
    `#!/usr/bin/env node
const fs = require("node:fs");
const args = process.argv.slice(2);
fs.appendFileSync(process.env.LOG, JSON.stringify({ args, comp: process.env.LDAI_COMP }) + "\\n");
if (args[2] === "signer" && !process.env.NO_SIGNATURE) {
  const file = args.at(-1);
  fs.writeFileSync(file + ".sig", require("node:crypto").hash("sha256", fs.readFileSync(file)));
}
`,
    { mode: 0o755 },
  );
  return {
    archive,
    run(bundles: string, env: Record<string, string> = {}) {
      const args = ["--target", target, "--bundles", bundles, "--config", "updater.json"];
      const result = NodeChildProcess.spawnSync(
        "bash",
        ["scripts/release-desktop.sh", "build", ...args],
        {
          cwd: root,
          env: {
            ...process.env,
            PATH: dir + NodePath.delimiter + process.env.PATH,
            NOT3_RELEASE_TARGET: target,
            UPDATER_ARGS: "--config updater.json",
            CARGO_TARGET_DIR: dir,
            LOG: log,
            ...env,
          },
          encoding: "utf8",
        },
      );
      const calls = NodeFS.readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line));
      return { result, args, calls };
    },
  };
}

NodeTest.it(
  "signs the smaller macOS archive with its app version and preserves every tar byte",
  (t) => {
    const { archive, run } = fixture(t);
    const { result, calls } = run("app,dmg");
    NodeAssert.equal(result.status, 0, result.stderr);
    const compressed = NodeFS.readFileSync(archive);
    NodeAssert.ok(compressed.length < original.length);
    NodeAssert.deepEqual(NodeZlib.gunzipSync(compressed), contents);
    NodeAssert.deepEqual(calls[1].args.slice(0, -1), [
      "exec",
      "tauri",
      "signer",
      "sign",
      "--app-version",
      config.version,
    ]);
    NodeAssert.equal(
      NodeFS.readFileSync(archive + ".sig", "utf8"),
      NodeCrypto.hash("sha256", compressed),
    );
  },
);

NodeTest.it(
  "a missing new signature fails the build without replacing the signed original",
  (t) => {
    const { archive, run } = fixture(t);
    NodeAssert.notEqual(run("app,dmg", { NO_SIGNATURE: "1" }).result.status, 0);
    NodeAssert.deepEqual(NodeFS.readFileSync(archive), original);
    NodeAssert.equal(NodeFS.readFileSync(archive + ".sig", "utf8"), "original signature");
  },
);

NodeTest.it("keeps the existing signature if recompression saves no bytes", (t) => {
  const { archive, run } = fixture(t);
  NodeFS.writeFileSync(archive, NodeZlib.gzipSync(""));
  const { result, calls } = run("app,dmg");
  NodeAssert.equal(result.status, 0, result.stderr);
  NodeAssert.equal(calls.length, 1);
  NodeAssert.equal(NodeFS.readFileSync(archive + ".sig", "utf8"), "original signature");
});

NodeTest.it("rejects a corrupt gzip stream before signing", (t) => {
  const { archive, run } = fixture(t);
  NodeFS.writeFileSync(archive, original.subarray(0, -8));
  const { result, calls } = run("app,dmg");
  NodeAssert.notEqual(result.status, 0);
  NodeAssert.equal(calls.length, 1);
});

NodeTest.it("unsigned builds do not require an updater archive", (t) => {
  const { archive, run } = fixture(t);
  NodeFS.rmSync(archive, { force: true });
  const { result, calls } = run("app,dmg", { UPDATER_ARGS: "" });
  NodeAssert.equal(result.status, 0, result.stderr);
  NodeAssert.equal(calls.length, 1);
});

NodeTest.it(
  "Linux uses Zstd for AppImage and XZ for deb while preserving the updater config",
  (t) => {
    const { result, args, calls } = fixture(t, "aarch64-unknown-linux-gnu").run("appimage,deb");
    NodeAssert.equal(result.status, 0, result.stderr);
    NodeAssert.deepEqual(calls[0].args, ["exec", "tauri", "build", "--no-bundle", ...args]);
    NodeAssert.deepEqual(calls[1].args.slice(0, -1), [
      "exec",
      "tauri",
      "bundle",
      ...args,
      "--config",
    ]);
    NodeAssert.equal(calls[1].comp, "zstd");
    NodeAssert.deepEqual(JSON.parse(calls[1].args.at(-1)).bundle.linux.deb.compression, {
      type: "xz",
      level: 6,
    });
  },
);

NodeTest.it("Windows uses the NSIS package directly", (t) => {
  const { result, args, calls } = fixture(t, "x86_64-pc-windows-msvc").run("nsis");
  NodeAssert.equal(result.status, 0, result.stderr);
  NodeAssert.equal(calls.length, 1);
  NodeAssert.deepEqual(calls[0].args, ["exec", "tauri", "build", ...args]);
});
