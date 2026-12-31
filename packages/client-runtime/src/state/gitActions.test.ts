import { SourceControlProviderKind, type VcsStatusResult } from "@t3tools/contracts";
import { describe, expect, it } from "vite-plus/test";
import { buildMenuItems, resolveQuickAction } from "./gitActions.ts";

function status(overrides: Partial<VcsStatusResult> = {}): VcsStatusResult {
  return {
    isRepo: true,
    hasPrimaryRemote: true,
    isDefaultRef: false,
    refName: "feature/test",
    hasWorkingTreeChanges: false,
    workingTree: { files: [], insertions: 0, deletions: 0 },
    hasUpstream: true,
    aheadCount: 0,
    behindCount: 0,
    pr: null,
    ...overrides,
  };
}

describe("git action copy", () => {
  it("never chains a pull request onto a Bitbucket Data Center push", () => {
    const pushed = status({
      sourceControlProvider: {
        kind: SourceControlProviderKind.make("bitbucket-data-center"),
        name: "Bitbucket Data Center",
        baseUrl: "https://bitbucket.example.test",
      },
      aheadOfDefaultCount: 1,
    });
    expect(buildMenuItems(pushed, false).map((item) => item.id)).toEqual(["commit", "push"]);
    expect(resolveQuickAction(pushed, false).disabled).toBe(true);
    expect(resolveQuickAction({ ...pushed, aheadCount: 1, hasUpstream: false }, false).action).toBe(
      "push",
    );
    expect(resolveQuickAction({ ...pushed, hasWorkingTreeChanges: true }, false).action).toBe(
      "commit_push",
    );
  });

  it("offers creating a PR after the feature branch has been fully pushed", () => {
    const pushed = status({ aheadCount: 0, behindCount: 0, aheadOfDefaultCount: 1 });
    expect(resolveQuickAction(pushed, false)).toMatchObject({
      disabled: false,
      kind: "run_action",
      action: "create_pr",
    });
    expect(resolveQuickAction({ ...pushed, isDefaultRef: true }, false, true).disabled).toBe(true);
  });

  it.each([
    { tracking: "with an upstream", hasUpstream: true },
    { tracking: "without an upstream", hasUpstream: false },
  ])("pushes existing commits from a clean default branch $tracking", ({ hasUpstream }) => {
    const cleanDefaultBranch = status({
      refName: "main",
      isDefaultRef: true,
      hasUpstream,
      aheadCount: 1,
    });
    expect(resolveQuickAction(cleanDefaultBranch, false, true)).toMatchObject({
      disabled: false,
      kind: "run_action",
      action: "push",
    });
  });
});
