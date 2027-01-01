import { ProviderDriverKind } from "@t3tools/contracts";
import { describe, expect, it } from "vite-plus/test";

import { resolveWizardNavigation } from "./AddProviderInstanceDialog.logic";
import { nativeRegistryAgentIds, supportsNativeDriver } from "./providerDriverMeta";

describe("native Copilot availability", () => {
  const driver = ProviderDriverKind.make("githubCopilot");
  const agentId = "github-copilot-cli";

  it("keeps the ACP option for old servers, including saved but unregistered instances", () => {
    for (const providers of [null, [], [{ driver, availability: "unavailable" as const }]]) {
      expect(supportsNativeDriver(driver, providers)).toBe(false);
      expect(nativeRegistryAgentIds(providers).has(agentId)).toBe(false);
    }
  });

  it("hides the registry duplicate for the registered default driver, even when disabled", () => {
    const providers = [{ driver, enabled: false }];
    expect(supportsNativeDriver(driver, providers)).toBe(true);
    expect(nativeRegistryAgentIds(providers).has(agentId)).toBe(true);
  });
});

describe("resolveWizardNavigation", () => {
  const invalidId = { instanceIdError: "Instance ID is required." };

  // regression: #2813 the wizard advanced past an invalid instance id
  it("blocks Next from Identity to Config while the instance id is invalid", () => {
    expect(resolveWizardNavigation(1, 2, 3, invalidId)).toEqual({
      kind: "blocked",
      step: 1,
      error: "Instance ID is required.",
    });
  });
});
