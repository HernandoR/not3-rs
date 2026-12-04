import { DpopProof, ManagedRelay } from "@t3tools/client-runtime/relay";
import { RelayWebClientId } from "@t3tools/contracts/relay";
import * as Layer from "effect/Layer";

import { loadOrCreateProofKey } from "./dpop";

const layerRelayDpopSigner = DpopProof.layerSigner({
  keyStore: "indexed-db",
  loadOrCreateKey: loadOrCreateProofKey(),
});

/**
 * The app has no hosted relay. client-runtime still requires a relay client, so it gets the
 * disabled one: with no relay URL, every call fails with `ManagedRelayUrlInvalidError`.
 */
export const layer = ManagedRelay.layer({ relayUrl: "", clientId: RelayWebClientId }).pipe(
  Layer.provideMerge(layerRelayDpopSigner),
);
