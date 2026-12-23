import { EnvironmentId } from "@t3tools/contracts";
import * as Option from "effect/Option";
import { describe, expect, it, vi } from "vite-plus/test";
import { act, render, stubGlobal } from "../../test/render";
import { APP_VERSION } from "~/branding";
import { RemoteServerUpdate } from "./RemoteServerUpdate";

const state = vi.hoisted(() => ({ managed: false, blocked: false, retry: vi.fn() }));
const environmentId = EnvironmentId.make("remote");
const target = { alias: "work", hostname: "work.example.org", port: 22, username: "dev" };
vi.mock("~/state/environments", () => ({
  useEnvironment: () => ({
    entry: {
      enabled: true,
      serverUpgrade: state.blocked ? { managedSshConnectionId: "ssh" } : undefined,
      target: { _tag: "SshConnectionTarget", connectionId: "ssh" },
      profile: Option.some({ _tag: "SshConnectionProfile", connectionId: "ssh", target }),
    },
  }),
}));
vi.mock("~/state/session", () => ({
  usePreparedConnection: () => Option.some(state.managed ? { managedSshConnectionId: "ssh" } : {}),
}));
vi.mock("~/state/managedPolicy", () => ({ useManagedPolicy: () => undefined }));
vi.mock("~/state/use-atom-command", () => ({ useAtomCommand: () => state.retry }));
vi.mock("~/connection/catalog", () => ({ environmentCatalog: {} }));

describe("remote server update help", () => {
  it.each([true, false])("shows the managed reconnect action (blocked: %s)", async (blocked) => {
    state.retry.mockClear();
    state.blocked = blocked;
    state.managed = !blocked;
    const disconnectSshEnvironment = vi.fn();
    const ensureSshEnvironment = vi.fn();
    using _bridge = stubGlobal("desktopBridge", { disconnectSshEnvironment, ensureSshEnvironment });
    await using screen = await render(<RemoteServerUpdate environmentId={environmentId} />, {
      locale: "zh",
    });
    const button = screen.container.querySelector("button")!;
    expect(button.textContent).toContain("重新连接并更新");
    await act(async () => button.click());
    expect(disconnectSshEnvironment).toHaveBeenCalledWith(target);
    expect(ensureSshEnvironment).toHaveBeenCalledWith(target, { issuePairingToken: false });
    expect(state.retry).toHaveBeenCalledWith(
      blocked ? { environmentId, enabled: true } : environmentId,
    );
  });

  it("shows manual instructions for an external server reached over SSH", async () => {
    state.blocked = false;
    state.managed = false;
    using _bridge = stubGlobal("desktopBridge", {});
    await using screen = await render(<RemoteServerUpdate environmentId={environmentId} />, {
      locale: "zh",
    });
    expect(screen.container.querySelector("button")).toBeNull();
    expect(screen.container.textContent).toContain("原启动参数");
    expect(screen.container.querySelector("code")?.textContent).toBe(
      `npx @not3code/not3@${APP_VERSION}`,
    );
  });

  it("omits commands for invalid registry versions", async () => {
    state.managed = false;
    state.blocked = false;
    await using screen = await render(
      <RemoteServerUpdate environmentId={environmentId} targetVersion="1.2.3 --extra" />,
    );
    expect(screen.container.querySelector("code")).toBeNull();
  });

  it.each([true, false])("respects the selected fleet version (managed: %s)", async (managed) => {
    state.blocked = false;
    state.managed = managed;
    using _bridge = stubGlobal("desktopBridge", {});
    const version = "9.8.7-beta.2";
    await using screen = await render(
      <RemoteServerUpdate environmentId={environmentId} targetVersion={version} />,
      { locale: "zh" },
    );
    expect(screen.container.querySelector("button")).toBeNull();
    if (managed) {
      expect(screen.container.textContent).toContain(`先将本机桌面应用更新到 ${version}`);
      expect(screen.container.querySelector("code")).toBeNull();
    } else {
      expect(screen.container.querySelector("code")?.textContent).toBe(
        `npx @not3code/not3@${version}`,
      );
    }
  });
});
