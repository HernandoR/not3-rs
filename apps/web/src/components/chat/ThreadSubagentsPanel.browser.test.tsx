import "~/index.css";

import { scopeThreadRef } from "@t3tools/client-runtime/environment";
import {
  EnvironmentId,
  NodeId,
  ProviderDriverKind,
  ThreadId,
  type OrchestrationV2Subagent,
  type OrchestrationV2ThreadFamily,
  type OrchestrationV2ThreadProjection,
} from "@t3tools/contracts";
import * as Cause from "effect/Cause";
import { AsyncResult, Atom } from "effect/reactivity";
import { expect, it, vi } from "vite-plus/test";

import { render } from "../../../test/render";
import { selectThreadRightPanelState, useRightPanelStore } from "../../rightPanelStore";
import { makeThreadProjectionFixture } from "../../test-fixtures";
import { ThreadSubagentsPanel } from "./ThreadSubagentsPanel";

const state = vi.hoisted(() => ({
  projection: null as OrchestrationV2ThreadProjection | null,
  family: null as Atom.Atom<AsyncResult.AsyncResult<OrchestrationV2ThreadFamily, unknown>> | null,
  operate: true,
  refresh: vi.fn(),
  dispatch: vi.fn(),
}));

vi.mock(import("../../state/environments"), async (original) => ({
  ...(await original()),
  useEnvironmentProviders: () => new Map(),
}));
vi.mock(import("./V2LifecycleRow"), () => ({ EnvironmentSubagentAvatar: () => <span /> }));
vi.mock(import("../ThreadRouteView"), () => ({ useOpenThreadFamily: () => {} }));
vi.mock(import("../../state/threads"), async (original) => {
  const actual = await original();
  return {
    ...actual,
    threadFamilies: {
      ...actual.threadFamilies,
      familyAtom: (() => state.family) as never,
      refresh: state.refresh,
    },
  };
});
vi.mock(import("../../state/entities"), async (original) => ({
  ...(await original()),
  useServerConfigs: (() => new Map([["environment", {}]])) as never,
  useQuietThreadProjection: (() => ({ projection: state.projection })) as never,
  useQuietThreadShell: () => null,
  useDescendantSubagentShells: () => [],
  useProjects: () => [],
  useHiddenThreadKeys: () => new Set(),
  useReopenedRemoteTasks: () => new Set(),
}));
vi.mock(import("../../state/session"), async (original) => ({
  ...(await original()),
  useEnvironmentScope: () => state.operate,
}));
vi.mock(import("../../state/use-atom-command"), () => ({
  useAtomCommand: () => state.dispatch,
}));

const environmentId = EnvironmentId.make("environment");
const childThreadId = ThreadId.make("child");
const projection = makeThreadProjectionFixture();
const threadRef = scopeThreadRef(environmentId, projection.thread.id);
const worker: OrchestrationV2Subagent = {
  id: NodeId.make("worker"),
  threadId: threadRef.threadId,
  runId: null,
  parentNodeId: NodeId.make("parent"),
  origin: "app_owned",
  createdBy: "agent",
  driver: ProviderDriverKind.make("codex"),
  providerInstanceId: projection.thread.providerInstanceId,
  providerThreadId: null,
  childThreadId,
  nativeTaskRef: null,
  prompt: "Read the docs",
  title: "Documentation",
  model: null,
  status: "running",
  result: null,
  startedAt: projection.thread.createdAt,
  completedAt: null,
  updatedAt: projection.thread.updatedAt,
};

function panel() {
  return (
    <div style={{ width: 390, height: 480 }}>
      <ThreadSubagentsPanel threadRef={threadRef} />
    </div>
  );
}

function setup() {
  useRightPanelStore.setState(useRightPanelStore.getInitialState());
  state.projection = { ...projection, subagents: [worker] };
  state.family = Atom.make(AsyncResult.success({ snapshotSequence: 0, threads: [] }));
  state.operate = true;
  state.refresh.mockClear();
  state.dispatch.mockReset().mockResolvedValue(AsyncResult.success(undefined));
}

it("opens a running child beside its parent and interrupts only that child", async () => {
  setup();
  await using screen = await render(panel());
  const row = screen.getByRole("button", { name: /Documentation.*Running/ });
  await row.click();
  expect(
    selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, threadRef),
  ).toMatchObject({
    activeSurfaceId: "thread:child",
    isOpen: true,
  });
  await screen.getByRole("button", { name: "Stop subagent Documentation" }).click();
  expect(state.dispatch).toHaveBeenCalledExactlyOnceWith({
    environmentId,
    input: { threadId: threadRef.threadId, subagentId: worker.id },
  });
});

it("keeps read-only users able to visit the child without offering Stop", async () => {
  setup();
  state.operate = false;
  await using screen = await render(panel());
  await expect.element(screen.getByText("Documentation")).toBeVisible();
  expect(screen.getByRole("button", { name: /Stop subagent/ }).all()).toHaveLength(0);
  await screen.getByText("Documentation").hover();
  await screen.getByRole("button", { name: "Open in main view" }).click();
  await vi.waitFor(() => expect(screen.router?.state.location.pathname).toBe("/environment/child"));
  expect(state.dispatch).not.toHaveBeenCalled();
});

it("presents a parked provider agent as waiting without offering Stop", async () => {
  setup();
  state.projection = {
    ...projection,
    subagents: [
      { ...worker, childThreadId: null, origin: "provider_native", status: "idle", parked: true },
    ],
  };
  await using screen = await render(panel());
  await expect.element(screen.getByText("Waiting")).toBeVisible();
  expect(screen.getByRole("button", { name: /Stop subagent/ }).all()).toHaveLength(0);
});

it("retries a failed family read for the correct thread", async () => {
  setup();
  state.projection = projection;
  state.family = Atom.make(
    AsyncResult.failure<OrchestrationV2ThreadFamily, Error>(
      Cause.fail(new Error("Connection lost")),
    ),
  );
  await using screen = await render(panel());
  await expect.element(screen.getByText("Could not load subagents")).toBeVisible();
  await screen.getByRole("button", { name: "Retry" }).click();
  expect(state.refresh).toHaveBeenCalledWith(expect.anything(), environmentId, threadRef.threadId);
});

it.each(["pending", "settled"])("distinguishes an empty %s family", async (phase) => {
  setup();
  state.projection = projection;
  if (phase === "pending") state.family = Atom.make(AsyncResult.initial());
  await using screen = await render(panel());
  await expect
    .element(screen.getByText(phase === "pending" ? "Loading…" : "No subagents yet"))
    .toBeVisible();
});
