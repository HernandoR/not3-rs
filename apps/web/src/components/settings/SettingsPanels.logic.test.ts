import { DEFAULT_SERVER_SETTINGS } from "@t3tools/contracts";
import { resolveServerBackgroundActivitySettings } from "@t3tools/shared/backgroundActivitySettings";
import * as Duration from "effect/Duration";
import { describe, expect, it } from "vite-plus/test";
import {
  autoSettleDaysField,
  backgroundActivityOverrideSettings,
  type AutoSettleDaysField,
  commitAutoSettleDaysField,
  editAutoSettleDaysField,
  syncAutoSettleDaysField,
} from "./SettingsPanels.logic";

describe("auto-settle days field", () => {
  const type = (field: AutoSettleDaysField, ...drafts: string[]) =>
    drafts.reduce(editAutoSettleDaysField, field);

  it("saves only the finished edit, never a value typed on the way", () => {
    const typed = type(autoSettleDaysField(14), "1", "", "3", "30");
    expect(typed.pending).toBeNull();

    const committed = commitAutoSettleDaysField(typed);
    expect(committed.submit).toBe(30);
    expect(commitAutoSettleDaysField(committed.field).submit).toBeNull();

    const confirmed = syncAutoSettleDaysField(committed.field, 30);
    expect(confirmed).toMatchObject({ saved: 30, draft: "30", pending: null });
  });

  it.each(["0", "91"])("restores the saved value for %j", (draft) => {
    const committed = commitAutoSettleDaysField(type(autoSettleDaysField(14), draft));
    expect(committed.submit).toBeNull();
    expect(committed.field.draft).toBe("14");
  });
});

describe("linked pull request refresh override", () => {
  it("commits a linked pull request refresh override as a custom profile", () => {
    const resolved = resolveServerBackgroundActivitySettings(DEFAULT_SERVER_SETTINGS);
    const next = backgroundActivityOverrideSettings(
      DEFAULT_SERVER_SETTINGS.backgroundActivity,
      resolved,
      { linkedPullRequestRefreshInterval: Duration.seconds(0) },
    );
    expect(next.backgroundActivity.profile).toBe("custom");
    expect(next.backgroundActivity.baseProfile).toBe("balanced");
    expect(next.backgroundActivity.overrides.linkedPullRequestRefreshInterval).toEqual(
      Duration.seconds(0),
    );
  });

  it("keeps the other interval override when one is edited", () => {
    const base = {
      schemaVersion: 1 as const,
      profile: "custom" as const,
      baseProfile: "balanced" as const,
    };
    const settings = (overrides: Record<string, Duration.Duration>) => {
      const backgroundActivity = { ...base, overrides };
      const server = { ...DEFAULT_SERVER_SETTINGS, backgroundActivity };
      return { backgroundActivity, resolved: resolveServerBackgroundActivitySettings(server) };
    };

    const withPr = settings({ linkedPullRequestRefreshInterval: Duration.minutes(9) });
    const afterGitEdit = backgroundActivityOverrideSettings(
      withPr.backgroundActivity,
      withPr.resolved,
      { automaticGitFetchInterval: Duration.seconds(45) },
    ).backgroundActivity.overrides;
    expect(afterGitEdit.linkedPullRequestRefreshInterval).toEqual(Duration.minutes(9));
    expect(afterGitEdit.automaticGitFetchInterval).toEqual(Duration.seconds(45));

    const withGit = settings({ automaticGitFetchInterval: Duration.seconds(45) });
    const afterPrEdit = backgroundActivityOverrideSettings(
      withGit.backgroundActivity,
      withGit.resolved,
      { linkedPullRequestRefreshInterval: Duration.minutes(9) },
    ).backgroundActivity.overrides;
    expect(afterPrEdit.automaticGitFetchInterval).toEqual(Duration.seconds(45));
    expect(afterPrEdit.linkedPullRequestRefreshInterval).toEqual(Duration.minutes(9));
  });
});
