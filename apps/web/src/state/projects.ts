import { createEnvironmentProjectAtoms } from "@t3tools/client-runtime/state/projects";
import { createProjectEnvironmentAtoms } from "@t3tools/client-runtime/state/projects";
import {
  createEnvironmentQueryAtomFamily,
  createEnvironmentRpcQueryAtomFamily,
} from "@t3tools/client-runtime/state/runtime";
import { request } from "@t3tools/client-runtime/rpc";
import { sourceControlClients } from "@t3tools/client-runtime/source-control-clients";
import { parseOriginUrlFromGitConfig } from "@t3tools/shared/git";
import { withoutRemoteUrlCredentials } from "@t3tools/shared/cloneUrl";
import * as Effect from "effect/Effect";
import { type RepositoryIdentity, WS_METHODS } from "@t3tools/contracts";

import { environmentCatalog } from "../connection/catalog";
import { connectionAtomRuntime } from "../connection/runtime";
import { environmentShell, environmentSnapshotAtom, expectsPrimaryEnvironment } from "./shell";
import { parseScopedProjectKey } from "@t3tools/client-runtime/environment";
import { AVAILABLE_CONNECTION_STATE } from "@t3tools/client-runtime/connection";
import { AsyncResult, Atom } from "effect/reactivity";
import { serverEnvironment } from "./server";

// Keep raw config (which may include credentials) out of the file reader cache.
// Colocated jj uses .git. Standalone jj keeps its Git backend inside .jj instead.
export const readCheckoutOrigin = Effect.fn("readCheckoutOrigin")(function* ({
  cwd,
  isGitRepository,
}: {
  cwd: string;
  isGitRepository: boolean;
}) {
  const read = (relativePath: string) =>
    request(WS_METHODS.projectsReadFile, {
      cwd,
      relativePath,
      allowMissing: true,
    }).pipe(Effect.map((file) => (file.truncated || file.exists === false ? null : file.contents)));
  if (isGitRepository) {
    const refs = yield* request(WS_METHODS.vcsListRefs, { cwd, limit: 1, refresh: true });
    if (!refs.isRepo || !refs.isAtRepositoryRoot) return null;
  } else {
    const type = yield* read(".jj/repo/store/type");
    if (type?.trim() !== "git") return null;
  }
  const config = yield* read(isGitRepository ? ".git/config" : ".jj/repo/store/git/config");
  const origin = config && parseOriginUrlFromGitConfig(config, { requireOrigin: true });
  if (!origin) return null;
  return {
    rootPath: cwd,
    canonicalKey: sourceControlClients.repositoryKeyFromRemote(origin),
    locator: {
      source: "git-remote",
      remoteName: "origin",
      remoteUrl: withoutRemoteUrlCredentials(origin),
    },
  } satisfies RepositoryIdentity;
});

export const checkoutOrigin = createEnvironmentQueryAtomFamily(connectionAtomRuntime, {
  label: "environment-data:projects:checkout-origin",
  execute: readCheckoutOrigin,
  staleTimeMs: 0,
});

export const environmentProjects = createEnvironmentProjectAtoms({
  catalogValueAtom: environmentCatalog.catalogValueAtom,
  snapshotAtom: environmentSnapshotAtom,
  // The server reports Git identities, but standalone jj has no .git at the root.
  fallbackIdentityAtom: (environmentId, cwd) =>
    checkoutOrigin({ environmentId, input: { cwd, isGitRepository: false } }),
  serverConfigValueAtom: serverEnvironment.configValueAtom,
});
export const projectEnvironment = createProjectEnvironmentAtoms(connectionAtomRuntime, {
  projectAtom: environmentProjects.projectAtom,
});
export const projectContentSearch = createEnvironmentRpcQueryAtomFamily(connectionAtomRuntime, {
  label: "environment-data:projects:search-contents",
  tag: WS_METHODS.projectsSearchContents,
  staleTimeMs: 5_000,
  idleTtlMs: 60_000,
});

export const defaultProjectFallbackReadyAtom = Atom.family((projectKey: string | null) =>
  Atom.make((get) => {
    const remembered = projectKey === null ? null : parseScopedProjectKey(projectKey);
    if (!remembered) return true;
    const catalog = get(environmentCatalog.catalogValueAtom);
    if (!catalog.isReady) return false;
    if (
      expectsPrimaryEnvironment() &&
      !Array.from(catalog.entries.values()).some(
        (entry) => entry.target._tag === "PrimaryConnectionTarget",
      )
    )
      return false;
    const entry = catalog.entries.get(remembered.environmentId);
    if (!entry?.enabled || entry.unsupportedReason !== undefined) return true;
    if (get(environmentShell.statusAtom(remembered.environmentId)) === "live") return true;
    const connection = AsyncResult.getOrElse(
      get(environmentCatalog.stateAtom(remembered.environmentId)),
      () => AVAILABLE_CONNECTION_STATE,
    );
    return (
      connection.phase === "offline" ||
      connection.phase === "blocked" ||
      (connection.phase === "backoff" && connection.attempt > 2)
    );
  }).pipe(Atom.withLabel(`web-default-project-fallback-ready:${projectKey}`)),
);
