import { DEFAULT_UNIFIED_SETTINGS } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";

import { APP_BASE_NAME, APP_DISPLAY_NAME } from "./branding";
import { resolveWindowTitle } from "./branding.logic";
import { getChangedBrowserSettingLabels } from "./components/settings/SettingsPanels.logic";

const { RENAMED } = vi.hoisted(() => ({ RENAMED: "Renamed Product" }));

vi.mock("@t3tools/shared/brand", async (original) => ({
  ...(await original<object>()),
  BRAND_NAME: RENAMED,
}));

describe("brand name", () => {
  it("comes from the brand constant in the window title, the About name and settings copy", () => {
    expect(APP_BASE_NAME).toBe(RENAMED);
    expect(APP_DISPLAY_NAME).toContain(RENAMED);
    expect(
      resolveWindowTitle({
        appDisplayName: APP_DISPLAY_NAME,
        projectTitle: "Project",
        threadTitle: "Thread",
        desktop: false,
      }),
    ).toContain(RENAMED);
    expect(
      getChangedBrowserSettingLabels({
        ...DEFAULT_UNIFIED_SETTINGS,
        pullRequestLinksOpenInApp: !DEFAULT_UNIFIED_SETTINGS.pullRequestLinksOpenInApp,
      }),
    ).toContain(`Open pull requests in ${RENAMED}`);
  });
});
