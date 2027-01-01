import { msg } from "gt-i18n";
import { translatableDetail } from "../errors/translatable.ts";
import {
  CLIENT_CAPABILITIES_QUERY_PARAM,
  HTTP_USAGE_LIMIT_SOURCES_CAPABILITY,
  ORCHESTRATION_PROTOCOL_QUERY_PARAM,
  ORCHESTRATION_PROTOCOL_VERSION,
  SETTINGS_SECRET_REFERENCES_CAPABILITY,
  type ExecutionEnvironmentDescriptor,
} from "@t3tools/contracts";

import { ConnectionBlockedError } from "./model.ts";
import { BRAND_NAME } from "@t3tools/shared/brand";
import { SUPPORTED_SERVERS } from "./supportedServers.ts";

export function orchestrationProtocolCompatibilityError(
  descriptor: ExecutionEnvironmentDescriptor,
): ConnectionBlockedError | null {
  // Servers shipped before negotiation use the original wire protocol.
  const serverProtocolVersion = descriptor.orchestrationProtocolVersion ?? 1;
  const isSupported = SUPPORTED_SERVERS.some(
    (supported) =>
      supported.serverVersion === descriptor.serverVersion &&
      supported.orchestrationProtocolVersion === serverProtocolVersion,
  );
  if (isSupported) {
    return null;
  }
  const supportedVersion = SUPPORTED_SERVERS.map((supported) => supported.serverVersion).join(", ");
  const supportedProtocol = [
    ...new Set(SUPPORTED_SERVERS.map((supported) => supported.orchestrationProtocolVersion)),
  ].join(", ");
  const versions = msg`Server version ${{ serverVersion: descriptor.serverVersion }} (orchestration protocol ${{ serverProtocol: serverProtocolVersion }}) is not supported. This client supports version ${{ supportedVersion }} (orchestration protocol ${{ supportedProtocol }}).`;
  const versionFields = {
    serverVersion: descriptor.serverVersion,
    supportedServerVersion: supportedVersion,
  };
  if (serverProtocolVersion === ORCHESTRATION_PROTOCOL_VERSION) {
    return new ConnectionBlockedError({
      reason: "unsupported",
      ...translatableDetail(
        msg`The server at ${{ host: descriptor.label }} is not a version this client supports.`,
        versions,
        // A server this app started is upgraded on connect, so this one was started elsewhere.
        msg`Another ${{ brand: BRAND_NAME }} install probably started it. Update that install, or stop its server on ${{ host: descriptor.label }}, then connect again.`,
      ),
      ...versionFields,
      serverNeedsUpgrade: true,
    });
  }
  return serverProtocolVersion > ORCHESTRATION_PROTOCOL_VERSION
    ? new ConnectionBlockedError({
        reason: "unsupported",
        ...translatableDetail(
          msg`This client is not supported by this server. Update your app or use a compatible release to connect to ${{ host: descriptor.label }}.`,
          versions,
        ),
        ...versionFields,
      })
    : new ConnectionBlockedError({
        reason: "unsupported",
        ...translatableDetail(
          msg`This client requires a newer server. Update ${{ brand: BRAND_NAME }} on ${{ host: descriptor.label }} to connect.`,
          versions,
        ),
        ...versionFields,
        serverNeedsUpgrade: true,
        ...(canSelfUpdate(descriptor) ? { serverUpdateRequired: true } : {}),
      });
}

function canSelfUpdate(descriptor: ExecutionEnvironmentDescriptor): boolean {
  const { serverSelfUpdate, desktopAppUpdate } = descriptor.capabilities;
  return (
    serverSelfUpdate !== undefined &&
    (serverSelfUpdate !== "desktop-managed" || desktopAppUpdate === true)
  );
}

export function appendOrchestrationProtocol(socketUrl: string): string {
  const url = new URL(socketUrl);
  url.searchParams.set(ORCHESTRATION_PROTOCOL_QUERY_PARAM, String(ORCHESTRATION_PROTOCOL_VERSION));
  url.searchParams.set(
    CLIENT_CAPABILITIES_QUERY_PARAM,
    [SETTINGS_SECRET_REFERENCES_CAPABILITY, HTTP_USAGE_LIMIT_SOURCES_CAPABILITY].join(","),
  );
  return url.toString();
}
