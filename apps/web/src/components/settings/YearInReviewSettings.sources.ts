import {
  connectionCatalogDisplayUrl,
  type EnvironmentConnectionPhase,
} from "@t3tools/client-runtime/connection";
import {
  AuthDiagnosticsReadScope,
  AuthOrchestrationReadScope,
  type AuthSessionState,
  type EnvironmentId,
  type WrappedHistory,
} from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import { Atom, type AsyncResult } from "effect/reactivity";
import { environmentPresentations } from "../../state/presentation";
import { localEnvironmentIdAtom } from "../../state/primaryEnvironment";
import { serverEnvironment } from "../../state/server";
import { environmentSession, sessionHasScope } from "../../state/session";

type SourceStatus = "ready" | "loading" | "offline" | "outdated" | "denied" | "failed";

export interface ReviewSource {
  readonly environmentId: EnvironmentId;
  readonly serverId: EnvironmentId;
  readonly label: string;
  readonly displayUrl: string | null;
  readonly local: boolean;
  readonly sessionId: string | undefined;
  readonly status: SourceStatus;
}

/** Several connection routes may present one server. Labels alone are not identities.
 * A local connection must never silently switch to a remote route. */
export function uniqueReviewSources(sources: readonly ReviewSource[]) {
  const byServer = new Map<EnvironmentId, ReviewSource>();
  for (const source of sources) {
    const known = byServer.get(source.serverId);
    if (
      !known ||
      source.local ||
      (!known.local && known.status !== "ready" && source.status === "ready")
    ) {
      byServer.set(source.serverId, source);
    }
  }
  return Array.from(byServer.values());
}

export function reviewSourceStatus(
  phase: EnvironmentConnectionPhase,
  supported: boolean | null,
  session: AsyncResult.AsyncResult<AuthSessionState, unknown> | null,
): SourceStatus {
  if (phase === "unsupported") return "outdated";
  if (phase === "connecting" || phase === "reconnecting") return "loading";
  if (phase !== "connected" || !session) return "offline";
  if (supported === null) return "loading";
  if (!supported) return "outdated";
  if (session._tag === "Initial") return "loading";
  if (session._tag === "Failure") return "failed";
  return sessionHasScope(session, AuthDiagnosticsReadScope) &&
    sessionHasScope(session, AuthOrchestrationReadScope)
    ? "ready"
    : "denied";
}

export const reviewSourcesAtom = Atom.make((get) => {
  const localId = get(localEnvironmentIdAtom);
  const sources: ReviewSource[] = [];
  for (const [environmentId, environment] of get(environmentPresentations.presentationsAtom)) {
    const config = environment.serverConfig?.environment;
    const phase = environment.connection.phase;
    const session =
      phase === "connected" ? get(environmentSession.sessionStateAtom(environmentId)) : null;
    sources.push({
      environmentId,
      serverId: config?.environmentId ?? environmentId,
      local: environmentId === localId,
      label: environment.entry.target.label,
      displayUrl: connectionCatalogDisplayUrl(environment.entry),
      status: reviewSourceStatus(
        phase,
        config ? config.capabilities.wrappedHistory === true : null,
        session,
      ),
      sessionId: session?._tag === "Success" ? session.value.sessionId : undefined,
    });
  }
  return uniqueReviewSources(sources);
});

type HistoryQuery = ReturnType<typeof serverEnvironment.wrappedHistory>;

/** Each selected computer has its own deadline. resultOnce unsubscribes from
 * the zero-TTL RPC on timeout or cancellation. A finished read lives only as
 * long as the selection and never survives losing access to that session. */
export function createReviewReader(
  sources: Atom.Atom<readonly ReviewSource[]>,
  history: (id: EnvironmentId) => HistoryQuery,
  timeoutMs = 15_000,
) {
  const read = Atom.family((key: string) => {
    const [id] = JSON.parse(key) as [EnvironmentId];
    return Atom.make((get) => {
      const query = history(id);
      get.refresh(query);
      return get.resultOnce(query, { suspendOnWaiting: true }).pipe(Effect.timeout(timeoutMs));
    }).pipe(Atom.setIdleTTL(0));
  });

  return Atom.family((key: string) => {
    const ids = new Set(JSON.parse(key) as EnvironmentId[]);
    return Atom.make((get) => {
      const available = get(sources);
      const histories: WrappedHistory[] = [];
      const failed: ReturnType<typeof read>[] = [];
      let pending = false;
      for (const id of ids) {
        const source = available.find((candidate) => candidate.environmentId === id);
        if (source?.status !== "ready") continue;
        const query = read(JSON.stringify([id, source.serverId, source.sessionId]));
        const result = get(query);
        if (result._tag === "Initial" || result.waiting) pending = true;
        else if (result._tag === "Failure") failed.push(query);
        else histories.push(result.value);
      }
      return { histories, pending, failed, missing: histories.length < ids.size };
    }).pipe(Atom.setIdleTTL(0));
  });
}

export const reviewReader = createReviewReader(reviewSourcesAtom, (environmentId) =>
  serverEnvironment.wrappedHistory({ environmentId, input: {} }),
);
