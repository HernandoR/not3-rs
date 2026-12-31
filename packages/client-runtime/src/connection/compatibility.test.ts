import {
  EnvironmentId,
  ORCHESTRATION_PROTOCOL_VERSION,
  type ExecutionEnvironmentDescriptor,
} from "@t3tools/contracts";
import { describe, expect, it } from "vite-plus/test";

import { SUPPORTED_SERVERS } from "./supportedServers.ts";
import {
  appendOrchestrationProtocol,
  orchestrationProtocolCompatibilityError,
} from "./compatibility.ts";

const descriptor = (orchestrationProtocolVersion?: number): ExecutionEnvironmentDescriptor => ({
  environmentId: EnvironmentId.make("environment-remote"),
  label: "Build Mac",
  platform: { os: "darwin", arch: "arm64" },
  serverVersion: SUPPORTED_SERVERS[0]!.serverVersion,
  ...(orchestrationProtocolVersion === undefined ? {} : { orchestrationProtocolVersion }),
  capabilities: { repositoryIdentity: true },
});

describe("orchestration protocol compatibility", () => {
  it("accepts the current protocol and announces it without disturbing socket credentials", () => {
    expect(
      orchestrationProtocolCompatibilityError(descriptor(ORCHESTRATION_PROTOCOL_VERSION)),
    ).toBeNull();

    const socketUrl = new URL(
      appendOrchestrationProtocol("wss://host.test/ws?wsTicket=secret&connectionMethod=relay"),
    );
    expect(socketUrl.searchParams.get("orchestrationProtocol")).toBe(
      String(ORCHESTRATION_PROTOCOL_VERSION),
    );
    expect(socketUrl.searchParams.get("clientCapabilities")).toBe(
      "settingsSecretReferences,httpUsageLimitSources",
    );
    expect(socketUrl.searchParams.get("wsTicket")).toBe("secret");
    expect(socketUrl.searchParams.get("connectionMethod")).toBe("relay");
  });

  it("blocks a different protocol before connecting", () => {
    const error = orchestrationProtocolCompatibilityError(
      descriptor(ORCHESTRATION_PROTOCOL_VERSION + 1),
    );
    expect(error).toMatchObject({ reason: "unsupported" });
    expect(error?.message).toContain("This client is not supported");
    expect(error).not.toHaveProperty("serverUpdateRequired");
    expect(error).not.toHaveProperty("serverNeedsUpgrade");
  });

  it("blocks a server outside the table and lists every supported version", () => {
    const supported = SUPPORTED_SERVERS[0]!;
    const error = orchestrationProtocolCompatibilityError({
      ...descriptor(supported.orchestrationProtocolVersion),
      serverVersion: "0.1.14",
    });
    expect(error).toMatchObject({
      reason: "unsupported",
      serverVersion: "0.1.14",
      supportedServerVersion: SUPPORTED_SERVERS.map((entry) => entry.serverVersion).join(", "),
    });
    expect(error?.message).toContain("0.1.14");
    for (const entry of SUPPORTED_SERVERS) {
      expect(error?.message).toContain(entry.serverVersion);
    }
  });

  it("tells the user to update or stop a same-protocol server that another install started", () => {
    const error = orchestrationProtocolCompatibilityError({
      ...descriptor(ORCHESTRATION_PROTOCOL_VERSION),
      serverVersion: "0.1.13",
    });
    expect(error?.message).toContain("Update that install, or stop its server on Build Mac");
  });

  it.each(SUPPORTED_SERVERS)("accepts the table entry for $serverVersion", (supported) => {
    expect(
      orchestrationProtocolCompatibilityError({
        ...descriptor(supported.orchestrationProtocolVersion),
        serverVersion: supported.serverVersion,
      }),
    ).toBeNull();
  });

  it("offers a remote update only for an older host that can update itself", () => {
    const older = descriptor(ORCHESTRATION_PROTOCOL_VERSION - 1);
    const withCapabilities = (capabilities: ExecutionEnvironmentDescriptor["capabilities"]) =>
      orchestrationProtocolCompatibilityError({ ...older, capabilities });

    expect(
      withCapabilities({ repositoryIdentity: true, serverSelfUpdate: "boot-service" }),
    ).toMatchObject({ serverUpdateRequired: true });
    expect(withCapabilities({ repositoryIdentity: true })).not.toHaveProperty(
      "serverUpdateRequired",
    );
    expect(
      withCapabilities({ repositoryIdentity: true, serverSelfUpdate: "desktop-managed" }),
    ).not.toHaveProperty("serverUpdateRequired");
    expect(
      withCapabilities({
        repositoryIdentity: true,
        serverSelfUpdate: "desktop-managed",
        desktopAppUpdate: true,
      }),
    ).toMatchObject({ serverUpdateRequired: true });
  });
});
