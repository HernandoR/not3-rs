import {
  EnvironmentId,
  ProjectId,
  type RepositoryIdentity,
  type ServerConfig,
} from "@t3tools/contracts";
import { AsyncResult, Atom, AtomRegistry } from "effect/reactivity";
import * as Option from "effect/Option";
import { describe, expect, it } from "vite-plus/test";

import { PrimaryConnectionTarget } from "../connection/model.ts";
import { createEnvironmentProjectAtoms } from "./projectEntities.ts";
import { v2Project, v2ShellSnapshot } from "./orchestrationV2TestFixtures.ts";

const environmentId = EnvironmentId.make("local");
const remoteEnvironmentId = EnvironmentId.make("remote");

function makeHarness(
  withConfig = true,
  fallbackIdentityAtom?: Parameters<
    typeof createEnvironmentProjectAtoms
  >[0]["fallbackIdentityAtom"],
) {
  const snapshotAtom = Atom.family((_environmentId: EnvironmentId) =>
    Atom.make({
      ...v2ShellSnapshot,
      projects: [
        { ...v2Project, title: "No project" },
        {
          ...v2Project,
          title: "No project",
          id: ProjectId.make("ordinary"),
          workspaceRoot: "/repo",
        },
      ],
    }),
  );
  const configAtom = Atom.family((_environmentId: EnvironmentId) =>
    Atom.make<(Pick<ServerConfig, "scratchWorkspaceRoot"> & { revision?: number }) | null>(null),
  );
  const catalogValueAtom = Atom.make({
    isReady: true,
    entries: new Map(
      [environmentId, remoteEnvironmentId].map((id) => [
        id,
        {
          target: new PrimaryConnectionTarget({
            environmentId: id,
            label: id,
            httpBaseUrl: `https://${id}.example.test`,
            wsBaseUrl: `wss://${id}.example.test`,
          }),
          profile: Option.none(),
          enabled: true,
        },
      ]),
    ),
  });
  const projects = createEnvironmentProjectAtoms({
    catalogValueAtom,
    snapshotAtom,
    ...(fallbackIdentityAtom ? { fallbackIdentityAtom } : {}),
    ...(withConfig ? { serverConfigValueAtom: configAtom } : {}),
  });
  return { registry: AtomRegistry.make(), projects, configAtom, snapshotAtom, catalogValueAtom };
}

describe("project scratch identity", () => {
  it("updates a loaded project when config arrives, preserving unrelated projects and snapshots", () => {
    const { registry, projects, configAtom, snapshotAtom } = makeHarness();
    try {
      const initial = registry.get(projects.projectsAtom);
      const source = registry.get(snapshotAtom(environmentId));
      registry.set(configAtom(environmentId), {
        scratchWorkspaceRoot: `${v2Project.workspaceRoot}/`,
      });
      const next = registry.get(projects.projectsAtom);

      expect(next[0]?.isScratch).toBe(true);
      expect(next[0]).not.toBe(initial[0]);
      expect(next.slice(1)).toEqual(initial.slice(1));
      for (let index = 1; index < initial.length; index++) {
        expect(next[index]).toBe(initial[index]);
      }
      expect(registry.get(snapshotAtom(environmentId))).toBe(source);
      expect(v2Project).not.toHaveProperty("isScratch");

      registry.set(configAtom(environmentId), {
        scratchWorkspaceRoot: v2Project.workspaceRoot,
        revision: 1,
      });
      expect(registry.get(projects.projectsAtom)).toBe(next);

      registry.set(configAtom(environmentId), { scratchWorkspaceRoot: "/repo" });
      const changedRoot = registry.get(projects.projectsAtom);
      expect(changedRoot[0]).not.toHaveProperty("isScratch");
      expect(changedRoot[1]?.isScratch).toBe(true);
      expect(changedRoot[2]).toBe(initial[2]);

      registry.set(configAtom(environmentId), null);
      expect(registry.get(projects.projectsAtom).every((project) => !project.isScratch)).toBe(true);
    } finally {
      registry.dispose();
    }
  });
});

it("groups a standalone jj checkout once its identity arrives and prefers a server identity", () => {
  const fallback = Atom.make<AsyncResult.AsyncResult<RepositoryIdentity | null>>(
    AsyncResult.initial(),
  );
  const { registry, projects, snapshotAtom } = makeHarness(true, () => fallback);
  const identity: RepositoryIdentity = {
    canonicalKey: "github.com/team/demo",
    locator: {
      source: "git-remote",
      remoteName: "origin",
      remoteUrl: "git@github.com:team/demo.git",
    },
    rootPath: v2Project.workspaceRoot,
  };
  try {
    const project = projects.projectAtom({ environmentId, projectId: v2Project.id });
    expect(registry.get(project)?.repositoryIdentity).toBeNull();
    registry.set(fallback, AsyncResult.success(identity));
    expect(registry.get(project)?.repositoryIdentity).toBe(identity);
    const serverIdentity = { ...identity, canonicalKey: "github.com/team/other" };
    registry.set(snapshotAtom(environmentId), {
      ...v2ShellSnapshot,
      projects: [{ ...v2Project, repositoryIdentity: serverIdentity }],
    });
    expect(registry.get(project)?.repositoryIdentity).toBe(serverIdentity);
  } finally {
    registry.dispose();
  }
});
