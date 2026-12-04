import * as NodeAssert from "node:assert/strict";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeTest from "node:test";

const repoRoot = NodePath.resolve(import.meta.dirname, "..");
const read = (file: string) => NodeFS.readFileSync(NodePath.join(repoRoot, file), "utf8");

NodeTest.it("mise pins the same Rust as rust-toolchain.toml", () => {
  const channel = /^channel\s*=\s*"([^"]+)"/m.exec(read("rust-toolchain.toml"))?.[1];
  const mise = /^rust\s*=\s*"([^"]+)"/m.exec(read("mise.toml"))?.[1];
  NodeAssert.ok(channel, "rust-toolchain.toml has no channel");
  NodeAssert.equal(mise, channel);
});
