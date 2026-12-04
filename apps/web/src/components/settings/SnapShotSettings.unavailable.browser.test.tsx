import { createDesktopBridge } from "@t3tools/tauri-bridge/bridge";
import { SnapshotStore } from "@t3tools/tauri-bridge/snapshot";
import { makeSnapshot } from "@t3tools/tauri-bridge/testing";
import { expect, it } from "vite-plus/test";

import { render, stubGlobal } from "../../../test/render";
import { SnapShotSettings } from "./SnapShotSettings";

// The Tauri shell does not ship screenshot capture; its bridge reports the unavailable state.
it("renders the capture switch disabled under the Tauri shell's bridge", async () => {
  using _bridge = stubGlobal(
    "desktopBridge",
    createDesktopBridge({
      snapshot: new SnapshotStore(makeSnapshot()),
      listen: () => () => undefined,
    }),
  );
  await using screen = await render(<SnapShotSettings />);

  await expect.element(screen.getByRole("switch").first()).toBeDisabled();
});
