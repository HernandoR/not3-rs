import { providerClients } from "@t3tools/client-runtime/provider-clients";
import type { ProviderDriverKind, ServerProvider } from "@t3tools/contracts";

export { providerClients };

type ProviderSnapshot = ReadonlyArray<Pick<ServerProvider, "driver" | "availability">>;

// The server lists registered drivers even when their default instance is
// disabled. Unavailable rows may just be saved instances from a newer server.
export function supportsNativeDriver(
  driver: ProviderDriverKind,
  providers: ProviderSnapshot | null,
): boolean {
  return (
    driver !== "githubCopilot" ||
    providers?.some((row) => row.driver === driver && row.availability !== "unavailable") === true
  );
}

export function nativeRegistryAgentIds(providers: ProviderSnapshot | null) {
  return new Set(
    providerClients.definitions.flatMap((definition) =>
      supportsNativeDriver(definition.driverKind, providers)
        ? (definition.acpRegistryAgentIds ?? [])
        : [],
    ),
  );
}
