import { EnvironmentId, ProjectId } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";

import { addProjectToMachine, withDecodedBom } from "./addProjectToMachine";

const rpc = vi.hoisted(() => ({ read: vi.fn(), command: vi.fn() }));

vi.mock("@t3tools/client-runtime/state/runtime", () => ({
  executeAtomQuery: rpc.read,
  runAtomCommand: rpc.command,
  squashAtomCommandFailure: vi.fn(),
}));
vi.mock("../state/projects", () => ({
  projectEnvironment: { readFile: (target: unknown) => target, writeFile: "write" },
}));
vi.mock("../state/sourceControl", () => ({
  sourceControlEnvironment: { startProjectClone: "clone" },
}));
vi.mock("../state/projectClones", () => ({
  environmentProjectClonesAtom: () => "clones",
}));
vi.mock("../rpc/atomRegistry", () => ({
  appAtomRegistry: {
    subscribe: () => () => {},
    get: () => [{ projectId: "copy", phase: "done" }],
  },
}));

describe("withDecodedBom", () => {
  it.each([
    ["restores a BOM the read decoded away", "FOO=bar\n", 11, "\uFEFFFOO=bar\n"],
    ["leaves text without a BOM alone", "FOO=bar\n", 8, "FOO=bar\n"],
    ["counts multi-byte characters as bytes", "KEY=é€\n", 10, "KEY=é€\n"],
  ])("%s", (_name, contents, byteLength, expected) => {
    expect(withDecodedBom({ contents, byteLength })).toBe(expected);
  });
});

describe("file transfers between environments", () => {
  it.each([
    [true, true, true],
    [true, false, false],
    [false, true, false],
    [false, false, false],
  ])("negotiates source=%s and target=%s", async (source, target, binary) => {
    const contents = binary ? "AP8=" : "hello";
    rpc.read.mockReset().mockResolvedValue({
      _tag: "Success",
      value: { contents, byteLength: binary ? 2 : 8, truncated: false },
    });
    rpc.command
      .mockReset()
      .mockResolvedValueOnce({
        _tag: "Success",
        value: { projectId: "copy", cwd: "/copy" },
      })
      .mockResolvedValueOnce({ _tag: "Success", value: {} });
    await addProjectToMachine(
      {
        source: {
          environmentId: EnvironmentId.make("one"),
          cwd: "/source",
          base64FileTransfer: source,
        },
        target: {
          environmentId: EnvironmentId.make("two"),
          label: "Two",
          base64FileTransfer: target,
        },
        projectId: ProjectId.make("copy"),
        title: "Copy",
        remoteUrl: "https://example.com/project.git",
        destinationPath: "/copy",
        files: ["ignored"],
        subdirectory: "",
      },
      { waitUntilReady: true },
    );
    const encoding = binary ? { encoding: "base64" } : {};
    expect(rpc.read.mock.calls[0]?.[1].input).toEqual({
      cwd: "/source",
      relativePath: "ignored",
      ...encoding,
    });
    expect(rpc.command.mock.calls[1]?.[1]).toBe("write");
    expect(rpc.command.mock.calls[1]?.[2].input).toEqual({
      cwd: "/copy",
      relativePath: "ignored",
      contents: binary ? "AP8=" : "\uFEFFhello",
      ...encoding,
    });
  });
});
