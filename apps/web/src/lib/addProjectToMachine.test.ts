import {
  EnvironmentSupervisor,
  AVAILABLE_CONNECTION_STATE,
  PrimaryConnectionTarget,
  type SupervisorConnectionState,
  type PreparedConnection,
} from "@t3tools/client-runtime/connection";
import type { RpcSession } from "@t3tools/client-runtime/rpc";
import * as SubscriptionRef from "effect/SubscriptionRef";
import * as Option from "effect/Option";
import { EnvironmentId, ProjectId } from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import { it } from "@effect/vitest";
import { beforeEach, describe, expect, vi } from "vite-plus/test";

import { projectEnvironment, readCheckoutOrigin } from "../state/projects";
import { sourceControlEnvironment } from "../state/sourceControl";
import { addProjectToMachine, withDecodedBom } from "./addProjectToMachine";

describe("withDecodedBom", () => {
  it.each([
    ["restores a BOM the read decoded away", "FOO=bar\n", 11, "\uFEFFFOO=bar\n"],
    ["leaves text without a BOM alone", "FOO=bar\n", 8, "FOO=bar\n"],
    ["counts multi-byte characters as bytes", "KEY=é€\n", 10, "KEY=é€\n"],
  ])("%s", (_name, contents, byteLength, expected) => {
    expect(withDecodedBom({ contents, byteLength })).toBe(expected);
  });
});

const { query, command, rpc } = vi.hoisted(() => ({
  query: vi.fn(),
  command: vi.fn(),
  rpc: vi.fn(),
}));
vi.mock(import("@t3tools/client-runtime/state/runtime"), async (original) => ({
  ...(await original()),
  executeAtomQuery: query,
  runAtomCommand: command,
}));
vi.mock(import("@t3tools/client-runtime/rpc"), async (original) => ({
  ...(await original()),
  request: rpc,
}));

const input = {
  source: { environmentId: EnvironmentId.make("laptop"), cwd: "/source" },
  target: { environmentId: EnvironmentId.make("mini"), label: "Mini" },
  title: "demo",
  projectId: ProjectId.make("demo"),
  remoteUrl: "git@github.com:team/demo.git",
  originKey: "github.com/team/demo",
  destinationPath: "~/demo",
  subdirectory: "",
  files: [".env"],
};
const cwd = "/home/user/demo";
const config = '[remote "origin"]\nurl = https://user:password@github.com/team/demo.git';

beforeEach(() => {
  query.mockReset();
  command.mockReset();
  rpc.mockReset();
});

const probe = Effect.fn("probe")(function* (isGitRepository: boolean) {
  const supervisor = EnvironmentSupervisor.EnvironmentSupervisor.of({
    target: new PrimaryConnectionTarget({
      environmentId: input.target.environmentId,
      label: input.target.label,
      httpBaseUrl: "https://mini.example.test",
      wsBaseUrl: "wss://mini.example.test",
    }),
    state: yield* SubscriptionRef.make<SupervisorConnectionState>(AVAILABLE_CONNECTION_STATE),
    session: yield* SubscriptionRef.make<Option.Option<RpcSession>>(Option.none()),
    prepared: yield* SubscriptionRef.make<Option.Option<PreparedConnection>>(Option.none()),
    connect: Effect.void,
    disconnect: Effect.void,
    retryNow: Effect.void,
  });
  return yield* readCheckoutOrigin({ cwd, isGitRepository }).pipe(
    Effect.provideService(EnvironmentSupervisor.EnvironmentSupervisor, supervisor),
  );
});

describe("checkout origin", () => {
  it.effect.each([true, false])("checks the checkout root and strips credentials (git=%s)", (git) =>
    Effect.gen(function* () {
      rpc
        .mockReturnValueOnce(
          Effect.succeed(git ? { isRepo: true, isAtRepositoryRoot: true } : { contents: "git" }),
        )
        .mockReturnValueOnce(Effect.succeed({ contents: config }));
      expect(yield* probe(git)).toEqual({
        rootPath: cwd,
        canonicalKey: input.originKey,
        locator: {
          source: "git-remote",
          remoteName: "origin",
          remoteUrl: "https://github.com/team/demo.git",
        },
      });
      expect(rpc.mock.calls[1]?.[1].relativePath).toBe(
        git ? ".git/config" : ".jj/repo/store/git/config",
      );
    }),
  );

  it.effect("rejects a subdirectory of a repository", () =>
    Effect.gen(function* () {
      rpc.mockReturnValueOnce(Effect.succeed({ isRepo: true, isAtRepositoryRoot: false }));
      expect(yield* probe(true)).toBeNull();
      expect(rpc).toHaveBeenCalledTimes(1);
    }),
  );

  it.effect("does not accept upstream in place of origin", () =>
    Effect.gen(function* () {
      rpc
        .mockReturnValueOnce(Effect.succeed({ isRepo: true, isAtRepositoryRoot: true }))
        .mockReturnValueOnce(Effect.succeed({ contents: config.replace("origin", "upstream") }));
      expect(yield* probe(true)).toBeNull();
    }),
  );
});

describe("addProjectToMachine", () => {
  it("registers the resolved checkout without cloning or touching ignored files during handoff", async () => {
    query
      .mockResolvedValueOnce({
        _tag: "Success",
        value: { workspaceRoot: cwd, isGitRepository: true },
      })
      .mockResolvedValueOnce({ _tag: "Success", value: { canonicalKey: input.originKey } });
    command.mockResolvedValueOnce({ _tag: "Success" });
    expect(await addProjectToMachine(input, { waitUntilReady: true })).toEqual({
      projectId: input.projectId,
      cloned: false,
    });
    expect(query).toHaveBeenCalledTimes(2);
    expect(command).toHaveBeenCalledTimes(1);
    expect(command.mock.calls[0]?.[1]).toBe(projectEnvironment.create);
    expect(command.mock.calls[0]?.[2]).toMatchObject({
      environmentId: input.target.environmentId,
      input: {
        workspaceRoot: cwd,
        projectId: input.projectId,
        createWorkspaceRootIfMissing: false,
      },
    });
  });

  it("leaves a different fork alone", async () => {
    query
      .mockResolvedValueOnce({
        _tag: "Success",
        value: { workspaceRoot: cwd, isGitRepository: true },
      })
      .mockResolvedValueOnce({ _tag: "Success", value: { canonicalKey: "github.com/other/demo" } });
    await expect(addProjectToMachine(input)).rejects.toThrow(/origin/);
    expect(command).not.toHaveBeenCalled();
  });

  it.each(["missing", "empty"])("still clones a %s destination", async (kind) => {
    if (kind === "missing") query.mockResolvedValueOnce({ _tag: "Failure" });
    else
      query
        .mockResolvedValueOnce({
          _tag: "Success",
          value: { workspaceRoot: cwd, isGitRepository: false },
        })
        .mockResolvedValueOnce({ _tag: "Success", value: null });
    command.mockResolvedValueOnce({ _tag: "Success", value: { projectId: input.projectId } });
    expect(await addProjectToMachine({ ...input, files: [] })).toEqual({
      projectId: input.projectId,
      cloned: true,
    });
    expect(command.mock.calls[0]?.[1]).toBe(sourceControlEnvironment.startProjectClone);
  });
});
