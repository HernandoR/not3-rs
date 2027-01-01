import { RegistryContext } from "@effect/atom-react";
import {
  AuthDiagnosticsReadScope,
  AuthOrchestrationReadScope,
  EnvironmentId,
  type AuthEnvironmentScope,
  type AuthSessionState,
  type WrappedHistory,
} from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import { AsyncResult, Atom, AtomRegistry } from "effect/reactivity";
import { expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";
import "~/index.css";
import { act, render, stubGlobal } from "../../../test/render";
import { YearInReviewSettings } from "./YearInReviewSettings";
import { type ReviewSource, reviewSourceStatus } from "./YearInReviewSettings.sources";

const fixture = vi.hoisted(() => ({
  sources: undefined as Atom.Writable<ReviewSource[]> | undefined,
  answer: vi.fn<(id: EnvironmentId) => Effect.Effect<WrappedHistory, Error>>(),
}));

// Exercise the real dialog and selectors without starting app-wide setting
// subscriptions. The full AppRoot scenarios cover the surrounding settings row.
vi.mock(import("./settingsLayout"), async (original) => ({
  ...(await original()),
  SettingsRow: ({ control }) => <>{control}</>,
}));

vi.mock(import("./YearInReviewSettings.sources"), async (original) => {
  const actual = await original();
  const { Atom } = await import("effect/reactivity");
  const { suspend } = await import("effect/Effect");
  const entries = Atom.make<ReviewSource[]>([]).pipe(Atom.keepAlive);
  fixture.sources = entries;
  const sources = Atom.map(entries, actual.uniqueReviewSources);
  const history = Atom.family((id: EnvironmentId) =>
    Atom.make(suspend(() => fixture.answer(id))).pipe(Atom.setIdleTTL(0)),
  );
  return {
    ...actual,
    reviewSourcesAtom: sources,
    reviewReader: actual.createReviewReader(sources, history, 500),
  };
});

const scopes: readonly AuthEnvironmentScope[] = [
  AuthDiagnosticsReadScope,
  AuthOrchestrationReadScope,
];
function computer(
  label: string,
  permissions: readonly AuthEnvironmentScope[] = scopes,
): ReviewSource {
  const environmentId = EnvironmentId.make(label);
  const session: AuthSessionState = {
    authenticated: true,
    scopes,
    permissions,
    auth: {
      policy: "remote-reachable",
      bootstrapMethods: ["one-time-token"],
      sessionMethods: ["bearer-access-token"],
      sessionCookieName: "t3_session",
    },
  };
  return {
    environmentId,
    label,
    local: label === "Local",
    displayUrl: null,
    serverId: environmentId,
    sessionId: "original",
    status: reviewSourceStatus("connected", true, AsyncResult.success(session)),
  };
}

const local = computer("Local");
const remote = computer("Studio");
const another = computer("Laptop");
const history = (id: EnvironmentId): WrappedHistory => ({
  threads: ["sensitive/path/" + id],
  models: [{ family: "codex", name: "Private model " + id }],
  prompts: [{ at: Date.UTC(2026, 6, 16, 18), t: 0, m: 0, f: "codex" }],
  spend: { since: 0, items: [{ t: 0, usd: 12.45 }] },
  tasks: [],
  settled: [],
  turns: [],
});

async function mount(initial: ReviewSource[], viewport = 1200) {
  await page.viewport(viewport, 900);
  const registry = AtomRegistry.make();
  registry.set(fixture.sources!, initial);
  const app = await render(
    <RegistryContext.Provider value={registry}>
      <YearInReviewSettings />
    </RegistryContext.Provider>,
  );
  return {
    set: (entries: ReviewSource[]) => act(async () => registry.set(fixture.sources!, entries)),
    async [Symbol.asyncDispose]() {
      try {
        await app[Symbol.asyncDispose]();
      } finally {
        registry.dispose();
        fixture.answer.mockReset();
      }
    },
  };
}

const button = (name: string) => page.getByRole("button", { name, exact: true });
const model = (label: string) => page.getByText("Private model " + label, { exact: true });
async function choose(name: string) {
  await userEvent.click(page.getByRole("combobox", { name: "Computer" }));
  await userEvent.click(page.getByRole("option", { name, exact: true }));
}

it("reads only the current choice, excludes ungranted routes and drops revoked results", async () => {
  const alias = { ...computer("Local alias"), serverId: local.serverId };
  fixture.answer.mockImplementation((id) => Effect.succeed(history(id)));
  await using app = await mount([
    alias,
    remote,
    local,
    computer("No threads", [AuthDiagnosticsReadScope]),
    computer("No diagnostics", [AuthOrchestrationReadScope]),
    { ...computer("Offline"), status: "offline" },
  ]);
  expect(fixture.answer).not.toHaveBeenCalled();
  await userEvent.click(button("View report"));
  await expect.element(model("Local")).toBeVisible();
  expect(fixture.answer.mock.calls).toEqual([["Local"]]);
  await choose("All connected computers");
  await expect.element(model("Studio")).toBeVisible();
  await expect.element(model("Local")).toBeVisible();
  expect(fixture.answer.mock.calls).toEqual([["Local"], ["Studio"]]);
  await userEvent.click(button("Share card"));
  const card = page.getByRole("img", { name: "2026 in review" });
  await expect.element(card).toBeVisible();
  await app.set([local, computer("Studio", []), another]);
  await expect.element(card).not.toBeInTheDocument();
  await expect.element(model("Studio")).not.toBeInTheDocument();
  await expect.element(model("Local")).toBeVisible();
  await expect
    .element(page.getByText("Some selected computers could not be included."))
    .toBeVisible();
  await expect.element(button("Share card")).not.toBeInTheDocument();
  expect(fixture.answer.mock.calls).toEqual([["Local"], ["Studio"]]);
  await choose("Laptop");
  await expect.element(model("Laptop")).toBeVisible();
  await expect.element(model("Local")).not.toBeInTheDocument();
  await app.set([local, { ...another, status: "offline" }]);
  await expect.element(model("Laptop")).not.toBeInTheDocument();
  await userEvent.keyboard("{Escape}");
  await expect.element(page.getByRole("dialog")).not.toBeInTheDocument();
  await userEvent.click(button("View report"));
  await expect.element(model("Local")).toBeVisible();
  expect(fixture.answer.mock.calls.at(-1)).toEqual(["Local"]);
});

it("times out one computer, keeps other results and retries only the failed read", async () => {
  const stopped = vi.fn();
  let slow = true;
  fixture.answer.mockImplementation((id) =>
    slow && id === remote.environmentId
      ? Effect.never.pipe(Effect.ensuring(Effect.sync(stopped)))
      : Effect.succeed(history(id)),
  );
  await using app = await mount([local, remote], 390);
  await userEvent.click(button("View report"));
  await expect.element(model("Local")).toBeVisible();
  await choose("All connected computers");
  await expect.element(button("Retry")).toBeVisible();
  expect(stopped).toHaveBeenCalledOnce();
  await expect.element(model("Local")).toBeVisible();
  slow = false;
  await userEvent.click(button("Retry"));
  await expect.element(model("Studio")).toBeVisible();
  expect(fixture.answer.mock.calls).toEqual([["Local"], ["Studio"], ["Studio"]]);
  await app.set([local, { ...remote, status: "offline" }]);
  await expect.element(model("Studio")).not.toBeInTheDocument();
  await expect.element(model("Local")).toBeVisible();
  await app.set([local, remote]);
  await expect.element(model("Studio")).toBeVisible();
  expect(fixture.answer.mock.calls).toEqual([["Local"], ["Studio"], ["Studio"], ["Studio"]]);
});

it("cancels pending history on close and refetches on an authorized session change", async () => {
  const stopped = vi.fn();
  fixture.answer.mockReturnValueOnce(Effect.succeed(history(local.environmentId)));
  fixture.answer.mockReturnValue(Effect.never.pipe(Effect.ensuring(Effect.sync(stopped))));
  await using app = await mount([local]);
  await userEvent.click(button("View report"));
  await expect.element(model("Local")).toBeVisible();
  await app.set([{ ...local, sessionId: "replaced" }]);
  await expect.element(model("Local")).not.toBeInTheDocument();
  await expect.element(page.getByText("Loading…")).toBeVisible();
  await userEvent.keyboard("{Escape}");
  await expect.poll(() => stopped.mock.calls.length).toBe(1);
  expect(fixture.answer).toHaveBeenCalledTimes(2);
});

it("exports the same local PNG for save and copy without rendering any private details", async () => {
  fixture.answer.mockImplementation((id) => Effect.succeed(history(id)));
  await using _app = await mount([local, remote], 390);
  await userEvent.click(button("View report"));
  await choose("Studio");
  await expect.element(model("Studio")).toBeVisible();
  await expect.element(page.getByText("$12.45")).toBeVisible();
  using printed = vi.spyOn(CanvasRenderingContext2D.prototype, "fillText");
  const copied = vi.fn<(bytes: Uint8Array) => Promise<void>>().mockResolvedValue(undefined);
  using _bridge = stubGlobal("desktopBridge", { writeClipboardPng: copied });
  using save = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  using objects = vi.spyOn(URL, "createObjectURL");
  using released = vi.spyOn(URL, "revokeObjectURL");
  await userEvent.click(button("Share card"));
  await expect.element(page.getByRole("img", { name: "2026 in review" })).toBeVisible();
  expect(save).not.toHaveBeenCalled();
  expect(copied).not.toHaveBeenCalled();
  await userEvent.click(button("Copy image"));
  await expect.element(button("Copied")).toBeVisible();
  await userEvent.click(button("Save image"));
  await expect.poll(() => save.mock.calls.length).toBe(1);
  const rendered = printed.mock.calls.map(([text]) => text);
  expect(rendered).toContain("Prompts");
  expect(rendered).toContain("Active days");
  expect(rendered.join(" ")).not.toMatch(/Studio|Local|sensitive|Private model|12\.45|\$/);
  const copiedPng = copied.mock.calls[0]![0];
  const saved = objects.mock.calls.at(-1)![0] as Blob;
  expect(saved.type).toBe("image/png");
  expect(Array.from(copiedPng.subarray(0, 8))).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
  expect(new Uint8Array(await saved.arrayBuffer())).toEqual(copiedPng);
  await expect.poll(() => released.mock.calls.length).toBeGreaterThan(0);
});

it("uses the browser clipboard only on click and hides clipboard errors", async () => {
  fixture.answer.mockImplementation((id) => Effect.succeed(history(id)));
  await using _app = await mount([local]);
  await userEvent.click(button("View report"));
  using copy = vi
    .spyOn(navigator.clipboard, "write")
    .mockRejectedValue(new Error("hidden details"));
  await userEvent.click(button("Share card"));
  expect(copy).not.toHaveBeenCalled();
  await userEvent.click(button("Copy image"));
  await expect.element(page.getByText("Could not copy image")).toBeVisible();
  expect(document.body.textContent).not.toContain("hidden details");
  expect(copy.mock.calls[0]![0][0]!.types).toEqual(["image/png"]);
});

it("releases the PNG on a failed save and lets the user retry", async () => {
  fixture.answer.mockImplementation((id) => Effect.succeed(history(id)));
  await using _app = await mount([local]);
  await userEvent.click(button("View report"));
  await userEvent.click(button("Share card"));
  using objects = vi.spyOn(URL, "createObjectURL");
  using released = vi.spyOn(URL, "revokeObjectURL");
  using save = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  save.mockImplementationOnce(() => {
    throw new Error("hidden details");
  });
  await userEvent.click(button("Save image"));
  await expect.element(page.getByText("Could not save image")).toBeVisible();
  expect(document.body.textContent).not.toContain("hidden details");
  await expect.poll(() => released.mock.calls.flat()).toContain(objects.mock.results[0]!.value);
  await userEvent.click(button("Save image"));
  await expect.poll(() => save.mock.calls.length).toBe(2);
  await expect.element(page.getByText("Could not save image")).not.toBeInTheDocument();
  await expect.poll(() => released.mock.calls.flat()).toContain(objects.mock.results[1]!.value);
});

it("never defaults to a remote computer and distinguishes two servers with the same label", async () => {
  fixture.answer.mockImplementation((id) => Effect.succeed(history(id)));
  await using _app = await mount([
    { ...remote, label: "Build", displayUrl: "https://studio.example.test" },
    { ...another, label: "Build", displayUrl: "https://laptop.example.test" },
  ]);
  await userEvent.click(button("View report"));
  await expect
    .element(page.getByText("Connect to your local environment to view this report."))
    .toBeVisible();
  expect(fixture.answer).not.toHaveBeenCalled();
  await choose("Build · laptop.example.test");
  await expect.element(model("Laptop")).toBeVisible();
  expect(fixture.answer.mock.calls).toEqual([["Laptop"]]);
  await choose("Build · studio.example.test");
  await expect.element(model("Studio")).toBeVisible();
  await expect.element(model("Laptop")).not.toBeInTheDocument();
  expect(fixture.answer.mock.calls).toEqual([["Laptop"], ["Studio"]]);
});
