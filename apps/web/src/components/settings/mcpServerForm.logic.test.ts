import {
  allowsMcpGateway,
  ManagedPolicySummary,
  McpGatewayServers,
  McpGatewaySignInCompleteInput,
  McpGatewaySignOutInput,
  ProjectId,
  requiredScopesForServerSettingsPatch,
  ServerSettings,
  ServerSettingsPatch,
  type McpServerConfig,
} from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { describe, expect, it } from "vite-plus/test";

import {
  configOf,
  draftOf,
  draftProblem,
  mcpRemovalInput,
  mcpServerPatch,
  mcpStartupChoice,
} from "./mcpServerForm.logic";
import {
  isMcpServerLocked,
  projectMcpServerConfigs,
  supportsProjectMcpServers,
} from "./toolsSettings.logic";

const saved: McpServerConfig = {
  enabled: false,
  transport: {
    type: "http",
    url: "https://tracker.example/mcp",
    headers: [{ name: "Authorization", value: "", sensitive: true, valueRedacted: true }],
    oauth: { clientId: "t3" },
  },
};

describe("MCP startup and project scope", () => {
  const projectId = ProjectId.make("repo");
  const other = ProjectId.make("other");
  const command: McpServerConfig = {
    enabled: true,
    transport: { type: "stdio", command: "watch", args: [], env: [] },
  };
  const decode = Schema.decodeUnknownSync(ServerSettings);
  const decodePatch = Schema.decodeUnknownSync(ServerSettingsPatch);
  const decodePolicy = Schema.decodeSync(ManagedPolicySummary);
  const decodeComplete = Schema.decodeSync(McpGatewaySignInCompleteInput);
  const current = decode({
    mcpGatewayEnabled: true,
    eagerMcpServers: ["watcher"],
    projectSettingsOverrides: {
      [projectId]: {
        mcpServers: { watcher: { ...command, eager: false }, inherited: { enabled: false } },
      },
    },
  });

  it("keeps the Labs opt-in off by default and never fabricates startup support", () => {
    expect(allowsMcpGateway(decode({}), undefined)).toBe(false);
    expect(allowsMcpGateway(decode({ mcpGatewayEnabled: false }), undefined)).toBe(false);
    const old = decode({ mcpGatewayEnabled: true });
    expect(allowsMcpGateway(old, undefined)).toBe(true);
    expect(mcpStartupChoice(old, undefined, undefined, "watcher")).toBeUndefined();
    expect(
      mcpStartupChoice({ ...current, mcpGatewayEnabled: false }, undefined, projectId, "watcher"),
    ).toBeUndefined();
    expect(mcpServerPatch("watcher", command, undefined)).toEqual({
      mcpServers: { watcher: command },
    });
    expect(mcpRemovalInput("watcher", undefined, false)).toEqual({ server: "watcher" });
  });

  it("rejects global rows returned by an older server and mismatched project replies", () => {
    const list = Schema.decodeUnknownSync(McpGatewayServers);
    const global = list({ enabled: true, servers: [] });
    const project = list({ ...global, projectId });
    expect(supportsProjectMcpServers(true, projectId, null)).toBe(false);
    expect(supportsProjectMcpServers(true, projectId, global)).toBe(false);
    expect(supportsProjectMcpServers(undefined, projectId, project)).toBe(false);
    expect(supportsProjectMcpServers(false, projectId, project)).toBe(false);
    expect(supportsProjectMcpServers(true, other, project)).toBe(false);
    expect(supportsProjectMcpServers(true, projectId, project)).toBe(true);
    expect(projectMcpServerConfigs(current, projectId)).toEqual({ watcher: command });
  });

  it("uses an explicit project false over a global true and follows managed limits and locks", () => {
    expect(mcpStartupChoice(current, undefined, projectId, "watcher")).toEqual({
      eager: false,
      locked: false,
    });
    expect(mcpStartupChoice(current, undefined, other, "watcher")).toEqual({
      eager: true,
      locked: false,
    });
    const locked = {
      organization: "Example",
      lockedSettings: [
        "eagerMcpServers",
        "mcpServers.watch",
        "projectSettingsOverrides.repo.mcpServers.local",
      ],
    };
    expect(mcpStartupChoice(current, locked, projectId, "watcher")).toEqual({
      eager: true,
      locked: true,
    });
    expect(isMcpServerLocked(locked, projectId, "watch")).toBe(true);
    expect(isMcpServerLocked(locked, projectId, "local")).toBe(true);
    expect(isMcpServerLocked(locked, other, "local")).toBe(false);
    expect(isMcpServerLocked(locked, projectId)).toBe(false);
    const denied = decodePolicy({
      ...locked,
      limits: { mcpGateway: false },
    });
    expect(allowsMcpGateway(current, denied)).toBe(false);
    expect(mcpStartupChoice(current, denied, projectId, "watcher")).toBeUndefined();
  });

  it("writes the startup choice only for command servers and only at the selected scope", () => {
    const global = decodePatch(mcpServerPatch("watcher", command, undefined, false));
    expect(global).toEqual({
      mcpServers: { watcher: command },
      setMcpServerEager: { name: "watcher", eager: false },
    });
    expect(mcpServerPatch("watcher", saved, undefined, true)).toEqual({
      mcpServers: { watcher: saved },
    });
    const project = decodePatch(mcpServerPatch("watcher", command, projectId, false));
    expect(project).toEqual({
      setProjectMcpServer: { projectId, name: "watcher", server: { ...command, eager: false } },
    });
    expect(
      mcpServerPatch("watcher", command, projectId).setProjectMcpServer?.server,
    ).not.toHaveProperty("eager");
    const remove = decodePatch(mcpServerPatch("watcher", null, projectId));
    expect(remove).toEqual({ removeProjectMcpServer: { projectId, name: "watcher" } });
    for (const patch of [global, project, remove]) {
      expect(requiredScopesForServerSettingsPatch(patch)).toEqual([
        "settings:write",
        "providers:manage",
      ]);
    }
  });

  it("keeps sign-in and grant removal scoped to the right configuration", () => {
    const complete = { server: "docs", projectId, callbackUrl: "http://localhost/signed-in" };
    expect(decodeComplete(complete)).toEqual(complete);
    const signOut = Schema.decodeUnknownSync(McpGatewaySignOutInput);
    expect(signOut(mcpRemovalInput("docs", projectId, true))).toEqual({
      server: "docs",
      projectId,
      removingFrom: projectId,
    });
    expect(signOut(mcpRemovalInput("docs", undefined, true))).toEqual({
      server: "docs",
      removingFrom: null,
    });
  });
});

describe("MCP server form", () => {
  it("keeps a saved secret, moves it on a rename, and keeps what the form doesn't edit", () => {
    const draft = draftOf("tracker", saved.transport);
    expect(configOf(draft, saved)).toEqual(saved);

    const renamed = {
      ...draft,
      variables: draft.variables.map((variable) => ({ ...variable, name: "X-Api-Key" })),
    };
    expect(configOf(renamed, saved).transport).toMatchObject({
      headers: [
        {
          name: "X-Api-Key",
          valueRedacted: true,
          storedAs: { server: "tracker", variable: "Authorization" },
        },
      ],
    });
  });

  it("keeps arguments exactly unless they're edited", () => {
    const args = ["--label", "", "two\nlines"];
    const draft = draftOf("notes", { type: "stdio", command: "notes-mcp", args, env: [] });
    expect(configOf(draft).transport).toMatchObject({ args });
    expect(configOf({ ...draft, args: "--label\nnew" }).transport).toMatchObject({
      args: ["--label", "new"],
    });
  });

  it("saves a registered OAuth client, keeping its saved secret", () => {
    const withClient: McpServerConfig = {
      enabled: true,
      transport: {
        type: "http",
        url: "https://gmailmcp.googleapis.com/mcp/v1",
        headers: [],
        oauth: {
          clientId: "1234.apps.googleusercontent.com",
          clientSecret: { value: "", sensitive: true, valueRedacted: true },
        },
      },
    };
    expect(configOf(draftOf("gmail", withClient.transport), withClient)).toEqual(withClient);
    const cleared = draftOf("gmail", withClient.transport);
    expect(
      configOf({ ...cleared, oauth: { ...cleared.oauth, manual: false } }).transport,
    ).not.toHaveProperty("oauth");
  });

  it("asks for a value an import left behind", () => {
    const draft = draftOf("tracker", {
      type: "http",
      url: "https://tracker.example/mcp",
      headers: [{ name: "Authorization", value: "", sensitive: true }],
    });
    expect(draftProblem(draft, new Set())).toMatchObject({ field: "variable", reason: "value" });
  });

  it("accepts a URL that comes from an environment variable", () => {
    const draft = draftOf("tracker", {
      type: "http",
      url: "${MCP_URL:-https://tracker.example/mcp}",
      headers: [],
    });
    expect(draftProblem(draft, new Set())).toBeUndefined();
    expect(
      draftProblem({ ...draft, url: "https://mcp.${MCP_DOMAIN}:${MCP_PORT}/mcp" }, new Set()),
    ).toBeUndefined();
    expect(
      draftProblem({ ...draft, url: "https://mcp.1${MCP_DOMAIN}:8${MCP_PORT}/mcp" }, new Set()),
    ).toBeUndefined();
    expect(
      draftProblem({ ...draft, url: "tracker.example/mcp?token=${MCP_TOKEN}" }, new Set()),
    ).toMatchObject({ field: "url", reason: "invalid" });
  });
});
