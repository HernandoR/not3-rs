import { connectionRoutes, type ConnectionCatalogEntry } from "@t3tools/client-runtime/connection";
import type { DesktopBridge, DesktopSshEnvironmentTarget } from "@t3tools/contracts";
import * as Option from "effect/Option";

/** Older hosts may both require a protocol upgrade and support the built-in updater. */
export function blockedServerUpdate(entry: ConnectionCatalogEntry) {
  if (entry.serverUpdateRequired) return "self-update";
  return entry.enabled && entry.serverUpgrade ? "guidance" : null;
}

export function managedUpdateTarget(
  entry: ConnectionCatalogEntry | undefined,
  connectionId: string | undefined,
) {
  if (!entry?.enabled || connectionId === undefined) return null;
  for (const route of connectionRoutes(entry)) {
    if (route.target._tag !== "SshConnectionTarget" || route.target.connectionId !== connectionId)
      continue;
    const profile = Option.getOrNull(route.profile);
    if (profile?._tag === "SshConnectionProfile" && profile.connectionId === connectionId)
      return profile.target;
  }
  return null;
}

export async function reconnectManagedServer(
  bridge: Pick<DesktopBridge, "disconnectSshEnvironment" | "ensureSshEnvironment">,
  target: DesktopSshEnvironmentTarget,
  retry: () => Promise<unknown>,
) {
  // A live forward bypasses the launcher. Reopen this exact route even if another wins the retry.
  await bridge.disconnectSshEnvironment(target);
  try {
    await bridge.ensureSshEnvironment(target, { issuePairingToken: false });
  } finally {
    await retry();
  }
}
