import {
  DEFAULT_MODEL_BY_PROVIDER,
  ProviderDriverKind,
  resolveProviderInstanceEnabled,
} from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { describe, expect, it } from "vite-plus/test";

import { copilotClient } from "./copilotClient.ts";
import { getProviderClient } from "./providerClients.ts";

describe("GitHub Copilot", () => {
  it("registers a native driver with an optional private token and a disabled default", () => {
    const driver = ProviderDriverKind.make("githubCopilot");
    expect(getProviderClient(driver)).toBe(copilotClient);
    expect(copilotClient.label).toBe("GitHub Copilot");
    expect(DEFAULT_MODEL_BY_PROVIDER[driver]).toBe("auto");
    expect(copilotClient.environmentFields).toContainEqual(
      expect.objectContaining({ name: "COPILOT_GITHUB_TOKEN", sensitive: true }),
    );
    const decode = Schema.decodeUnknownSync(copilotClient.settingsSchema);
    expect(decode({})).toEqual({ enabled: false, binaryPath: "copilot", customModels: [] });
    expect(decode({ binaryPath: "/opt/bin/copilot" }).binaryPath).toBe("/opt/bin/copilot");
    expect(resolveProviderInstanceEnabled({ driver, config: {} })).toBe(false);
    expect(resolveProviderInstanceEnabled({ driver, enabled: true, config: {} })).toBe(true);
  });
});
