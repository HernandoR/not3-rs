import { EnvironmentId } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";

const LOCAL = EnvironmentId.make("local");
const REMOTE = EnvironmentId.make("remote");

// The desktop app: the bridge has a preview group, and Ferrum offers its headless browser.
vi.mock("~/env", () => ({ isElectron: true }));
vi.mock("~/previewStateStore", () => ({ isPreviewSupportedInRuntime: () => true }));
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
