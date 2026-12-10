import type { DesktopLocalServerState } from "@t3tools/contracts";
import { createDesktopBridge } from "@t3tools/tauri-bridge/bridge";
import { SnapshotStore } from "@t3tools/tauri-bridge/snapshot";
import { makeSnapshot } from "@t3tools/tauri-bridge/testing";
import { expect, it } from "vite-plus/test";

import { render, stubGlobal } from "../../../test/render";
import { LocalServerBlockingScreen } from "./LocalServerBlockingScreen";

// Interpolated values arrive wrapped in Unicode bidi isolates.
const plainText = (element: Element) => (element.textContent ?? "").replace(/[\u2066-\u2069]/g, "");

const bridgeWith = (localServer: DesktopLocalServerState) =>
  stubGlobal(
    "desktopBridge",
    createDesktopBridge({
      snapshot: new SnapshotStore(makeSnapshot({ localServer })),
      listen: () => () => undefined,
    }),
  );

it("names both migration levels and the Electron release when the home is refused", async () => {
  using _bridge = bridgeWith({
    state: "blocked",
    outcome: { kind: "migrationMismatch", found: 120, pinned: 119, electronRelease: "v0.1.0" },
  });
  await using screen = await render(<LocalServerBlockingScreen />);

  const dialog = screen.getByRole("alertdialog");
  await expect.element(dialog).toBeVisible();
  const text = plainText(dialog.element());
  expect(text).toContain("migration 120");
  expect(text).toContain("migration 119");
  expect(text).toContain("Not3 Code v0.1.0 (Electron)");
});

it("says the Electron app may hold the data when another server owns it", async () => {
  using _bridge = bridgeWith({
    state: "blocked",
    outcome: { kind: "ownedByOther", pid: 42, version: "0.1.12" },
  });
  await using screen = await render(<LocalServerBlockingScreen />);

  const dialog = screen.getByRole("alertdialog");
  await expect.element(dialog).toBeVisible();
  expect(plainText(dialog.element())).toContain("the Electron version of Not3 Code");
});

it("names both migration levels and the backup when the migration fails", async () => {
  using _bridge = bridgeWith({
    state: "failed",
    reason: {
      kind: "migrationFailed",
      from: 121,
      to: 133,
      backup: "/home/me/.not3/userdata/backups/statev2-before-migration-121-to-133.sqlite",
      exitCode: 1,
    },
  });
  await using screen = await render(<LocalServerBlockingScreen />);

  const dialog = screen.getByRole("alertdialog");
  await expect.element(dialog).toBeVisible();
  const text = plainText(dialog.element());
  expect(text).toContain("from migration 121 to 133");
  expect(text).toContain("statev2-before-migration-121-to-133.sqlite");
});

it("stays out of the way while the server runs", async () => {
  using _bridge = bridgeWith({ state: "ready", port: 3773 });
  await using screen = await render(<LocalServerBlockingScreen />);

  expect(screen.container.childElementCount).toBe(0);
});
