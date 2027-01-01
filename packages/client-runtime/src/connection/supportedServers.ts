import { ORCHESTRATION_PROTOCOL_VERSION } from "@t3tools/contracts";

export interface SupportedServer {
  readonly serverVersion: string;
  readonly orchestrationProtocolVersion: number;
}

/** Servers this client was verified against. Any other server is refused. */
export const SUPPORTED_SERVERS: ReadonlyArray<SupportedServer> = [
  { serverVersion: "0.1.18", orchestrationProtocolVersion: ORCHESTRATION_PROTOCOL_VERSION },
  { serverVersion: "0.1.15", orchestrationProtocolVersion: ORCHESTRATION_PROTOCOL_VERSION },
];
