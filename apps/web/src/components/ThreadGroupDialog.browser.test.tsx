import "~/index.css";

import { EnvironmentId, ProjectId, ThreadId, type ThreadGroup } from "@t3tools/contracts";
import * as Cause from "effect/Cause";
import { AsyncResult } from "effect/reactivity";
import { expect, it, vi } from "vite-plus/test";
import { page } from "vite-plus/test/browser";

import { render } from "../../test/render";
import { AppAtomRegistryProvider } from "../rpc/atomRegistry";
import { makeThreadFixture } from "../test-fixtures";
import { openThreadGroupDialog, ThreadGroupDialogHost } from "./ThreadGroupDialog";

const state = vi.hoisted(() => ({
  dispatch: vi.fn(),
  report: vi.fn(),
  shells: [] as ReturnType<typeof makeThreadFixture>[],
}));

vi.mock(import("../state/use-orchestration-command"), () => ({
  useOrchestrationCommand: () => state.dispatch,
}));
vi.mock(import("../state/entities"), async (original) => ({
  ...(await original()),
  readThreadShells: () => state.shells,
}));
vi.mock(import("../state/threads"), async (original) => {
  const actual = await original();
  const { Atom } = await import("effect/reactivity");
  const snapshot = Atom.make(null);
  return {
    ...actual,
    threadFamilies: { ...actual.threadFamilies, snapshotAtom: (() => snapshot) as never },
    environmentThreadShells: {
      ...actual.environmentThreadShells,
      listedThreadGroupsAtom: Atom.make<ThreadGroup[]>([]),
      threadShellsAtom: Atom.make([]),
      delegatedUnderParentAtom: Atom.make(new Set<string>()),
    },
  };
});
vi.mock(import("./ui/toast"), async (original) => {
  const actual = await original();
  return { ...actual, toastManager: { ...actual.toastManager, add: state.report } };
});

const id = ThreadId.make("same-id");
const local = makeThreadFixture({ id, environmentId: EnvironmentId.make("local") });
const remote = makeThreadFixture({
  id,
  environmentId: EnvironmentId.make("remote"),
  projectId: ProjectId.make("remote-project"),
});

function renderDialog() {
  return render(
    <AppAtomRegistryProvider>
      <ThreadGroupDialogHost />
    </AppAtomRegistryProvider>,
  );
}

it("retries just the failed environment with the same new group id and original precondition", async () => {
  state.dispatch
    .mockReset()
    .mockResolvedValueOnce(AsyncResult.success(undefined))
    .mockResolvedValueOnce(AsyncResult.failure(Cause.fail(new Error("Connection lost"))))
    .mockResolvedValueOnce(AsyncResult.success(undefined));
  state.report.mockClear();
  const previous = { id: "old", name: "Earlier" };
  const threads = [local, { ...remote, group: previous }];
  state.shells = threads;
  openThreadGroupDialog({ kind: "add", threads });
  await using _screen = await renderDialog();
  await page.getByRole("textbox", { name: "Group name" }).fill("  周末发布  ");
  await page.getByRole("button", { name: "Create group" }).click();
  await vi.waitFor(() => expect(state.report).toHaveBeenCalledOnce());
  const group = state.dispatch.mock.calls[0]![0].input.group;
  expect(group).toEqual({ id: expect.any(String), name: "周末发布" });
  const retry = {
    environmentId: remote.environmentId,
    input: { threadId: id, group, expectedGroup: previous },
  };
  expect(state.dispatch).toHaveBeenNthCalledWith(1, {
    environmentId: local.environmentId,
    input: { threadId: id, group, expectedGroup: null },
  });
  expect(state.dispatch).toHaveBeenNthCalledWith(2, retry);
  await page.getByRole("button", { name: "Add to group" }).click();
  await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
  expect(state.dispatch).toHaveBeenCalledTimes(3);
  expect(state.dispatch).toHaveBeenNthCalledWith(3, retry);
});

it("removing a group icon updates members on every machine and leaves a namesake alone", async () => {
  state.dispatch.mockReset().mockResolvedValue(AsyncResult.success(undefined));
  const group: ThreadGroup = {
    id: "project",
    name: "Launch",
    icon: { kind: "emoji", emoji: "🎉" },
  };
  const threads = [
    { ...local, group },
    { ...remote, group },
  ];
  state.shells = [...threads, makeThreadFixture({ group: { id: "different", name: "Launch" } })];
  openThreadGroupDialog({ kind: "rename", group, threads });
  await using _screen = await renderDialog();
  await page.getByRole("button", { name: "Remove icon" }).click();
  await page.getByRole("button", { name: "Save" }).click();
  await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
  expect(state.dispatch).toHaveBeenCalledTimes(2);
  for (const thread of threads) {
    expect(state.dispatch).toHaveBeenCalledWith({
      environmentId: thread.environmentId,
      input: { threadId: id, group: { id: "project", name: "Launch" }, expectedGroup: group },
    });
  }
});
