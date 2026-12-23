import type { ProviderAuthState, ProviderInstallState } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";

import {
  profileTransferUnavailable,
  settleAuthorizationPage,
  settleProviderInstall,
  trackRemoteSignIn,
} from "./CodexSetupSection.logic";

const install = (overrides: Partial<ProviderInstallState>) =>
  ({
    driver: "codex",
    operationId: "op-1",
    phase: "downloading",
    downloadedBytes: 0,
    totalBytes: null,
    version: "0.2.0",
    installedVersion: "0.1.0",
    canRemove: true,
    message: null,
    ...overrides,
  }) as ProviderInstallState;

const auth = (overrides: Partial<ProviderAuthState>) =>
  ({
    instanceId: "codex",
    phase: "starting",
    flowId: "flow-1",
    authorizationUrl: null,
    expiresAt: null,
    message: null,
    ...overrides,
  }) as ProviderAuthState;

describe("settleProviderInstall", () => {
  it("settles on the started operation's terminal phase", () => {
    const started = install({ operationId: "op-2" });
    expect(
      settleProviderInstall(
        started,
        install({ operationId: "op-2", phase: "succeeded", installedVersion: "0.2.0" }),
      ),
    ).toBe(true);
    expect(settleProviderInstall(started, install({ operationId: "op-2", phase: "failed" }))).toBe(
      false,
    );
    expect(
      settleProviderInstall(started, install({ operationId: "op-2", phase: "cancelled" })),
    ).toBe(false);
  });

  it("settles immediately when start reused an existing runtime", () => {
    expect(settleProviderInstall(install({ operationId: null, phase: "succeeded" }), null)).toBe(
      true,
    );
    expect(
      settleProviderInstall(
        install({ operationId: null, phase: "idle", installedVersion: null }),
        null,
      ),
    ).toBe(false);
  });
});

describe("settleAuthorizationPage", () => {
  it("waits for its own flow to reach the browser step", () => {
    expect(settleAuthorizationPage(null, "flow-1")).toBeUndefined();
    expect(settleAuthorizationPage(auth({ phase: "starting" }), "flow-1")).toBeUndefined();
    expect(
      settleAuthorizationPage(auth({ phase: "waiting", authorizationUrl: "https://a" }), "flow-1"),
    ).toBe("https://a");
    expect(
      settleAuthorizationPage(
        auth({
          phase: "waiting",
          authorizationUrl: "https://a",
          interaction: {
            type: "browser",
            id: "interaction-1",
            url: "https://b",
            requiresConsent: false,
          } as ProviderAuthState["interaction"],
        }),
        "flow-1",
      ),
    ).toBe("https://b");
  });
});

describe("Codex device authorization", () => {
  it("keeps device verification out of the desktop callback listener", () => {
    const url = "https://auth.openai.com/codex/device";
    const state = auth({
      phase: "waiting",
      authorizationUrl: url,
      interaction: {
        type: "deviceCode",
        id: "deviceCode",
        url,
        userCode: "1234-ABCD",
      },
    });
    expect(settleAuthorizationPage(state, "flow-1")).toBeNull();
  });
  it("only falls back on an explicit unsupported export", () => {
    const failure = {
      _tag: "ProviderSetupError",
      operation: "export",
      detail: "This provider does not support ChatGPT profile transfer.",
    };
    expect(profileTransferUnavailable(failure)).toBe(true);
    expect(profileTransferUnavailable({ ...failure, operation: "import" })).toBe(false);
    expect(profileTransferUnavailable({ ...failure, detail: "Permission denied" })).toBe(false);
  });
});

describe("remote Codex sign-in lifetime", () => {
  it("cancels a reconnect reply received after unmount before starting handoff", () => {
    const operation = new AbortController();
    const cancel = vi.fn();
    operation.abort();
    expect(trackRemoteSignIn(operation.signal, "late", cancel)).toBeNull();
    expect(cancel.mock.calls).toEqual([["late"]]);
  });

  it("cancels only once if the card closes while waiting and the handoff also fails", () => {
    const operation = new AbortController();
    const cancel = vi.fn();
    const remote = trackRemoteSignIn(operation.signal, "waiting", cancel);
    operation.abort();
    remote?.cancel();
    expect(cancel.mock.calls).toEqual([["waiting"]]);
  });

  it("disarms cancellation when import fails and the flow is explicitly cancelled", () => {
    const operation = new AbortController();
    const cancel = vi.fn();
    const remote = trackRemoteSignIn(operation.signal, "failed", cancel);
    remote?.cancel();
    operation.abort();
    expect(cancel.mock.calls).toEqual([["failed"]]);
  });

  it("lets the explicit Cancel button take over cleanup only once", () => {
    const operation = new AbortController();
    const cancel = vi.fn();
    const remote = trackRemoteSignIn(operation.signal, "explicit", cancel);
    if (remote?.disarm()) cancel(remote.flowId);
    operation.abort();
    expect(remote?.disarm()).toBe(false);
    expect(cancel.mock.calls).toEqual([["explicit"]]);
  });

  it("leaves a successfully imported account alone on unmount or a new attempt", () => {
    const operation = new AbortController();
    const cancel = vi.fn();
    const remote = trackRemoteSignIn(operation.signal, "done", cancel);
    remote?.disarm();
    operation.abort();
    remote?.cancel();
    expect(cancel).not.toHaveBeenCalled();
  });
});
