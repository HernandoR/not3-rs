import { SourceControlProviderKind, type RepositoryIdentity } from "@t3tools/contracts";
import {
  hostAccountsFor,
  readHostCredentialSettings,
} from "@t3tools/client-runtime/source-control-clients";
import { describe, expect, it } from "vite-plus/test";

import {
  accountRuleCandidates,
  effectiveHostAccount,
  emptyHostAccountGroup,
  groupHostAccounts,
  newOverrideAccount,
  nextAccountRules,
  nextHostAccountChoices,
  withSavedRuleHosts,
} from "./SourceControlAccountSettings.logic";

describe("GitHub account rules", () => {
  const github = SourceControlProviderKind.make("github");
  const repo = (host: string, owner: string, name: string): RepositoryIdentity => ({
    canonicalKey: `${host}/${owner}/${name}`,
    locator: {
      source: "git-remote",
      remoteName: "origin",
      remoteUrl: `https://${host}/${owner}/${name}.git`,
    },
    provider: github,
    owner,
    name,
  });

  it("normalizes persisted keys and follows repo, owner, pinned and active logins in order", () => {
    const { hosts } = readHostCredentialSettings(
      {
        sourceControlHosts: {
          github: {
            hosts: {
              "GitHub.com": {
                account: "personal",
                owners: { " Acme ": "work" },
                repositories: { "ACME/App": "special", "acme/web": "work" },
              },
            },
          },
        },
      },
      "github",
    );
    const choice = hosts["github.com"];
    expect(hostAccountsFor(choice, " Acme/App ")).toEqual(["special", "work", "personal"]);
    expect(hostAccountsFor(choice, "acme/Web")).toEqual(["work", "personal"]);
    expect(hostAccountsFor(choice, "acme")).toEqual(["work", "personal"]);
    expect(hostAccountsFor(choice, "other/tool")).toEqual(["personal"]);
    const group = {
      ...emptyHostAccountGroup("github.com"),
      activeAccount: "active",
      selectable: ["personal", "work"],
    };
    expect(effectiveHostAccount(group, choice, "acme/app")).toBe("work");
    expect(effectiveHostAccount({ ...group, selectable: ["personal"] }, choice, "acme/app")).toBe(
      "personal",
    );
    expect(effectiveHostAccount({ ...group, selectable: ["active"] }, choice, "acme/app")).toBe(
      "active",
    );
  });

  it("offers only projects of this provider and host, once per repository and owner", () => {
    const web = repo("github.com", "Acme", "Web");
    const others = [
      repo("github.com", "Tools", "CLI"),
      repo("github.local", "Private", "CLI"),
      { ...web, name: "issue", provider: SourceControlProviderKind.make("gitlab") },
    ];
    expect(
      accountRuleCandidates(github, "github.com", [web, web, ...others, null], {
        enabled: true,
        owners: { acme: "work" },
        repositories: { "tools/cli": "personal" },
      }),
    ).toEqual({
      owners: ["tools"],
      repositories: ["acme/web"],
    });
  });

  it("keeps environment tokens and broken logins out of the picker", () => {
    const host = "github.com";
    const groups = groupHostAccounts([
      {
        host,
        account: "from-env",
        active: true,
        authenticated: true,
        environmentVariable: "GH_TOKEN",
      },
      { host, account: "saved", active: false, authenticated: true },
      { host, account: "expired", active: false, authenticated: false },
    ]);
    expect(groups[0]).toMatchObject({
      selectable: ["saved"],
      activeAccount: "saved",
      environmentVariable: "GH_TOKEN",
      broken: [{ account: "expired" }],
    });
  });
});

describe("nextHostAccountChoices", () => {
  it("pins an account, keeps other hosts, and drops a host back on the CLI defaults", () => {
    const other = { "ghe.acme.test": { enabled: false } };
    const pinned = nextHostAccountChoices(other, "github.com", { account: "work" });
    expect(pinned).toEqual({ ...other, "github.com": { enabled: true, account: "work" } });

    const disabled = nextHostAccountChoices(pinned, "github.com", { enabled: false });
    expect(disabled["github.com"]).toEqual({ enabled: false, account: "work" });

    expect(
      nextHostAccountChoices(disabled, "github.com", { enabled: true, account: null }),
    ).toEqual(other);
  });
});

describe("account rules", () => {
  it("keeps owner and repository rules through a host change, and drops the host once all go", () => {
    const owners = nextAccountRules(undefined, "Acme", "work");
    const repositories = nextAccountRules(undefined, "Acme/Handbook", "docs");
    const ruled = nextHostAccountChoices(
      nextHostAccountChoices({}, "github.com", { owners }),
      "github.com",
      { repositories },
    );
    const pinned = nextHostAccountChoices(ruled, "github.com", { account: "personal" });
    expect(pinned).toEqual({
      "github.com": {
        enabled: true,
        account: "personal",
        owners: { acme: "work" },
        repositories: { "acme/handbook": "docs" },
      },
    });

    const cleared = nextHostAccountChoices(pinned, "github.com", {
      account: null,
      owners: nextAccountRules(owners, "acme", null),
      repositories: nextAccountRules(repositories, "acme/handbook", null),
    });
    expect(cleared).toEqual({});
  });

  it("starts a new override on a login other than the one it reads as now", () => {
    const group = {
      ...emptyHostAccountGroup("github.com"),
      activeAccount: "personal",
      selectable: ["personal", "work"],
    };
    const choice = { enabled: true, owners: { acme: "work" } };
    expect(newOverrideAccount(group, choice, "owner", "other")).toBe("work");
    expect(newOverrideAccount(group, choice, "repository", "acme/web")).toBe("personal");
  });
});

describe("withSavedRuleHosts", () => {
  it("keeps a host gh no longer lists while it has rules, so they can be cleared", () => {
    const discovered = [{ ...emptyHostAccountGroup("github.com"), selectable: ["personal"] }];
    expect(
      withSavedRuleHosts(discovered, {
        "github.com": { enabled: true, owners: { acme: "work" } },
        "ghe.acme.test": { enabled: true, repositories: { "acme/web": "work" } },
        "ghe.other.test": { enabled: true, account: "pinned" },
      }).map((group) => group.host),
    ).toEqual(["github.com", "ghe.acme.test"]);
  });
});
