import { EnvironmentId, ThreadId } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";

const LOCAL = EnvironmentId.make("local");
const REMOTE = EnvironmentId.make("remote");

// The desktop app: the bridge has a preview group, and Ferrum offers its headless browser.
vi.mock("~/env", () => ({ isElectron: true }));
const preview = vi.hoisted(() => ({
  openBrowser: vi.fn(),
  record: vi.fn(),
  apply: vi.fn(),
}));
vi.mock("~/previewStateStore", () => ({
  isPreviewSupportedInRuntime: () => true,
  applyPreviewServerSnapshot: preview.apply,
}));
vi.mock("~/browserHistoryStore", () => ({ recordVisitForThread: preview.record }));
vi.mock("~/rightPanelStore", () => ({
  useRightPanelStore: { getState: () => ({ openBrowser: preview.openBrowser }) },
}));
vi.mock("./browserDefaults", () => ({
  resolveBrowserDefaults: async () => ({
    profileId: "default",
    viewport: { _tag: "freeform" },
    zoomFactor: 1.2,
    appearance: "dark",
  }),
}));
vi.mock("./browserLinkTarget", async () => ({
  ...(await import("./webUrl")),
  resolveBrowserLinkTargetPreference: async () => "app",
}));
vi.mock("~/state/entities", () => ({
  readEnvironmentSupportsServerBrowser: () => true,
  useEnvironmentSupportsServerBrowser: () => true,
}));
vi.mock("~/state/primaryEnvironment", async () => {
  const { Atom } = await import("effect/reactivity");
  return { primaryEnvironmentIdAtom: Atom.make(EnvironmentId.make("local")) };
});
vi.mock("~/connection/catalog", async () => {
  const { Atom } = await import("effect/reactivity");
  const entries = new Map([
    ["local", { target: { _tag: "PrimaryConnectionTarget" } }],
    ["remote", { target: { _tag: "SshConnectionTarget" } }],
  ]);
  return { environmentCatalog: { catalogValueAtom: Atom.make({ entries }) } };
});
vi.mock("./browserTargetResolver", () => ({
  tunnelsEnvironmentLoopback: (target: { _tag: string } | undefined) =>
    target?._tag !== "PrimaryConnectionTarget",
}));

describe("preview runtime in the desktop app", () => {
  it.each([LOCAL, REMOTE])(
    "opens a terminal's loopback URL on its thread and machine (%s)",
    async (environmentId) => {
      const { openTerminalLinkInPreview } =
        await import("../components/preview/openTerminalLinkInPreview");
      const threadRef = { environmentId, threadId: ThreadId.make("same-thread-id") };
      const url = "http://127.0.0.1:3100/debug";
      const snapshot = { tabId: "tab-" + environmentId };
      const openPreview = vi.fn().mockResolvedValue({ _tag: "Success", value: snapshot });
      const fallbackToBrowser = vi.fn();
      const input = { threadRef, url, openPreview, fallbackToBrowser };
      await openTerminalLinkInPreview({ ...input, forceBrowser: false });
      expect(openPreview).toHaveBeenCalledWith({
        environmentId,
        input: {
          threadId: threadRef.threadId,
          url,
          profileId: "default",
          viewport: { _tag: "freeform" },
          ...(environmentId === REMOTE
            ? { runtime: "server", zoomFactor: 1.2, colorScheme: "dark" }
            : {}),
        },
      });
      expect(preview.apply).toHaveBeenCalledWith(threadRef, snapshot);
      expect(preview.record).toHaveBeenCalledWith(threadRef, url);
      expect(preview.openBrowser).toHaveBeenCalledWith(threadRef, snapshot.tabId);
      expect(fallbackToBrowser).not.toHaveBeenCalled();
      await openTerminalLinkInPreview({ ...input, forceBrowser: true });
      expect(fallbackToBrowser).toHaveBeenCalledOnce();
      expect(openPreview).toHaveBeenCalledOnce();
    },
  );

  it("streams an agent's server tab from Ferrum instead of hosting a webview", async () => {
    const { rendersServerTabNatively } = await import("./previewRuntime");
    expect(rendersServerTabNatively(LOCAL, LOCAL, { runtime: "server" })).toBe(false);
  });

  it("opens the user's tabs in the desktop webview where it reaches the environment's localhost", async () => {
    const { previewRuntimeFor } = await import("./previewRuntime");
    expect(previewRuntimeFor(LOCAL)).toBeUndefined();
    expect(previewRuntimeFor(REMOTE)).toBe("server");
  });
});
