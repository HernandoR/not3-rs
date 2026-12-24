import { SshConnectionProfile, SshConnectionTarget } from "@t3tools/client-runtime/connection";
import { EnvironmentId } from "@t3tools/contracts";
import * as Option from "effect/Option";
import { describe, expect, it, vi } from "vite-plus/test";
import {
  blockedServerUpdate,
  managedUpdateTarget,
  reconnectManagedServer,
} from "./RemoteServerUpdate.logic";

const host = { hostname: "dev.example.org", alias: "dev", username: "user", port: 22 };
const route = (connectionId: string) => {
  const identity = { environmentId: EnvironmentId.make("dev"), label: "dev", connectionId };
  return {
    target: new SshConnectionTarget(identity),
    profile: Option.some(
      new SshConnectionProfile({ ...identity, target: { ...host, alias: connectionId } }),
    ),
  };
};
const entry = { ...route("first"), enabled: true, alternateRoutes: [route("active")] };

describe("remote server updates", () => {
  it("prefers the built-in updater even when the old server also needs a protocol upgrade", () => {
    const outdated = { ...entry, serverUpgrade: {} };
    expect(blockedServerUpdate({ ...outdated, serverUpdateRequired: true })).toBe("self-update");
    expect(blockedServerUpdate(outdated)).toBe("guidance");
    expect(blockedServerUpdate({ ...outdated, enabled: false })).toBeNull();
    expect(blockedServerUpdate(entry)).toBeNull();
  });

  it("uses only the route the launcher identified as managed", () => {
    expect(managedUpdateTarget(entry, "active")?.alias).toBe("active");
    expect(managedUpdateTarget(entry, undefined)).toBeNull();
    expect(managedUpdateTarget(entry, "removed")).toBeNull();
    expect(managedUpdateTarget({ ...entry, enabled: false }, "active")).toBeNull();
    expect(managedUpdateTarget(undefined, "active")).toBeNull();
  });

  it("drops the cached forward before launching without re-pairing, then retries RPC", async () => {
    const disconnectSshEnvironment = vi.fn(async () => {});
    const ensureSshEnvironment = vi.fn(async () => ({
      target: host,
      pairingToken: null,
      httpBaseUrl: "http://localhost",
      wsBaseUrl: "ws://localhost",
    }));
    const retry = vi.fn(async () => {});
    await reconnectManagedServer({ disconnectSshEnvironment, ensureSshEnvironment }, host, retry);
    expect(disconnectSshEnvironment).toHaveBeenCalledWith(host);
    expect(ensureSshEnvironment).toHaveBeenCalledWith(host, { issuePairingToken: false });
    expect(disconnectSshEnvironment).toHaveBeenCalledBefore(ensureSshEnvironment);
    expect(ensureSshEnvironment).toHaveBeenCalledBefore(retry);
  });

  it("restores connection attempts and reports a launcher failure", async () => {
    const retry = vi.fn(async () => {});
    await expect(
      reconnectManagedServer(
        {
          disconnectSshEnvironment: async () => {},
          ensureSshEnvironment: async () => {
            throw new Error("launch failed");
          },
        },
        host,
        retry,
      ),
    ).rejects.toThrow("launch failed");
    expect(retry).toHaveBeenCalledOnce();
  });
});
