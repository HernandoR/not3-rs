import type { DesktopLocalServerState } from "@t3tools/contracts";
import { createDesktopBridge } from "@t3tools/tauri-bridge/bridge";
import { SnapshotStore } from "@t3tools/tauri-bridge/snapshot";
import { makeSnapshot } from "@t3tools/tauri-bridge/testing";
import { expect, it, vi } from "vite-plus/test";
import { userEvent } from "vite-plus/test/browser";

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

it("explains a divergent history even if both migration numbers are the same", async () => {
  using _bridge = bridgeWith({
    state: "blocked",
    outcome: { kind: "migrationMismatch", found: 185, pinned: 185, electronRelease: null },
  });
  await using screen = await render(<LocalServerBlockingScreen />);
  const text = plainText(screen.getByRole("alertdialog").element());
  expect(text).toContain("migration 185");
  expect(text).toContain("migration history does not match");
  expect(text).toContain("No data was changed.");
  expect(text).not.toContain("Electron");
});

it("distinguishes a newer database without recommending an unknown release", async () => {
  using _bridge = bridgeWith({
    state: "blocked",
    outcome: { kind: "migrationMismatch", found: 186, pinned: 185, electronRelease: null },
  });
  await using screen = await render(<LocalServerBlockingScreen />);
  const text = plainText(screen.getByRole("alertdialog").element());
  expect(text).toContain("migration 186");
  expect(text).toContain("uses migration 185");
  expect(text).toContain("No data was changed.");
  expect(text).not.toContain("Electron");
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

it("offers a manual draft without disclosing the backup path when settings are blocked", async () => {
  const openExternal = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  const localServer: DesktopLocalServerState = {
    state: "failed",
    reason: {
      kind: "migrationFailed",
      from: 133,
      to: 185,
      backup: "/Users/PRIVATE/backup.sqlite",
      exitCode: 1,
    },
  };
  using _bridge = stubGlobal("desktopBridge", {
    getLocalServerState: () => localServer,
    getClientPlatform: () => "darwin",
    feedbackLog: async () => ["09:00:00Z ERROR database migration", "error: PRIVATE"],
    openExternal,
  });
  await using screen = await render(<LocalServerBlockingScreen />);
  const dialog = screen.getByRole("alertdialog");
  await userEvent.click(screen.getByText("Feedback").element());
  await userEvent.click(screen.getByText("Preview issue body").element());
  const anchor = dialog.element().querySelector("a")!;
  const preview = dialog.element().querySelector("pre")!;
  await expect.poll(() => preview.textContent).toContain("ERROR database migration");
  const href = anchor.href;
  const url = new URL(href);
  expect(url.origin + url.pathname).toBe("https://github.com/HernandoR/not3-rs/issues/new");
  expect(url.searchParams.get("title")).toBe("Not3 Code failed to start");
  expect(url.searchParams.get("body")).toBe(preview.textContent);
  expect(preview.textContent).toContain("ERROR startup failed");
  expect(href).not.toContain("PRIVATE");
  expect(openExternal).not.toHaveBeenCalled();
  await userEvent.click(anchor);
  expect(openExternal).toHaveBeenCalledExactlyOnceWith(href);
  await expect.element(screen.getByRole("alert")).toBeVisible();
  expect(anchor.href).toBe(href);
  await userEvent.click(screen.getByRole("checkbox").element());
  expect(preview.textContent).not.toContain("Session log");
  expect(new URL(anchor.href).searchParams.get("body")).toBe(preview.textContent);
  await userEvent.click(anchor);
  expect(openExternal).toHaveBeenNthCalledWith(2, anchor.href);
  expect(screen.getByRole("alert").query()).toBeNull();
});

it("stays out of the way while the server runs", async () => {
  using _bridge = bridgeWith({ state: "ready", port: 3773 });
  await using screen = await render(<LocalServerBlockingScreen />);

  expect(screen.container.childElementCount).toBe(0);
});
