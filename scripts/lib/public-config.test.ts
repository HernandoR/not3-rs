// @effect-diagnostics nodeBuiltinImport:off - Tests exercise root env file precedence directly.
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { afterEach, describe, expect, it } from "vite-plus/test";

import { loadRepoEnv } from "./public-config.ts";

const temporaryDirectories: string[] = [];

afterEach(() => {
  for (const directory of temporaryDirectories.splice(0)) {
    NodeFS.rmSync(directory, { recursive: true, force: true });
  }
});

describe("loadRepoEnv", () => {
  it("layers .env, then .env.local, then the shell", () => {
    const repoRoot = makeTemporaryDirectory();
    NodeFS.writeFileSync(
      NodePath.join(repoRoot, ".env"),
      "ONLY_ROOT=root\nROOT_AND_LOCAL=root\nEVERYWHERE=root\n",
    );
    NodeFS.writeFileSync(
      NodePath.join(repoRoot, ".env.local"),
      "ROOT_AND_LOCAL=local\nEVERYWHERE=local\n",
    );

    const env = loadRepoEnv({ baseEnv: { EVERYWHERE: "shell" }, repoRoot });

    expect(env).toMatchObject({
      ONLY_ROOT: "root",
      ROOT_AND_LOCAL: "local",
      EVERYWHERE: "shell",
    });
  });

  it("reads only the shell when no env files exist", () => {
    const env = loadRepoEnv({ baseEnv: { FROM_SHELL: "1" }, repoRoot: makeTemporaryDirectory() });

    expect(env).toEqual({ FROM_SHELL: "1" });
  });
});

function makeTemporaryDirectory() {
  const directory = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "public-config-"));
  temporaryDirectories.push(directory);
  return directory;
}
