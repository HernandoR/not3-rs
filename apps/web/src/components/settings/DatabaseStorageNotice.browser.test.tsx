import { RegistryProvider } from "@effect/atom-react";
import {
  DatabaseReclaimError,
  type DatabaseStorageStatus,
  EnvironmentId,
} from "@t3tools/contracts";
import * as Exit from "effect/Exit";
import { expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";
import "~/index.css";
import { render } from "../../../test/render";
import { toastManager } from "../ui/toast";
import { DatabaseStorageNotice } from "./DatabaseStorageNotice";

const state = vi.hoisted(() => ({
  rows: [] as Array<{
    environmentId: EnvironmentId;
    status: DatabaseStorageStatus;
    reclaimable: boolean;
  }>,
  reclaim: vi.fn(),
}));

vi.mock(import("../../state/server"), async (original) => {
  const actual = await original();
  const { Atom } = await import("effect/reactivity");
  const recommendations = Atom.make(() => state.rows);
  return {
    ...actual,
    serverEnvironment: {
      ...actual.serverEnvironment,
      databaseCompactionRecommendations: () => recommendations,
    },
  };
});
vi.mock(import("../../state/use-atom-command"), async (original) => ({
  ...(await original()),
  useAtomCommand: (() => state.reclaim) as never,
}));

const environmentId = EnvironmentId.make("test-database-storage");
const legacy: DatabaseStorageStatus = {
  databaseBytes: 6 * 1024 ** 3,
  reclaimableBytes: 2 * 1024 ** 3,
  incrementalVacuumEnabled: false,
  compactCommand: "t3 doctor --base-dir example",
  canReclaim: true,
};
const online: DatabaseStorageStatus = {
  ...legacy,
  incrementalVacuumEnabled: true,
  canReclaimIncremental: true,
  reclaimMode: "online",
};
const button = (name: string) => page.getByRole("button", { name, exact: true });
const dialogText = () => page.getByRole("alertdialog").element().textContent;
function show(status: DatabaseStorageStatus, reclaimable = true) {
  state.reclaim.mockReset();
  state.rows = [{ environmentId, status, reclaimable }];
  return render(
    <RegistryProvider>
      <DatabaseStorageNotice environments={[{ environmentId, label: "Workstation" }]} />
    </RegistryProvider>,
  );
}

it("requires confirmation for online cleanup and never waits for a restart", async () => {
  using notify = vi.spyOn(toastManager, "add").mockReturnValue("test");
  await using screen = await show(online);
  const pending = Promise.withResolvers<Exit.Exit<void>>();
  state.reclaim.mockReturnValue(pending.promise);
  expect(screen.container.textContent).toContain("2.0 GiB on Workstation");
  expect(screen.container.textContent).toContain("stays online");
  await userEvent.click(button("Reclaim"));
  await expect.poll(dialogText).toContain("stays online");
  expect(document.body.textContent).not.toMatch(/restart|offline|doctor/i);
  await userEvent.click(button("Cancel"));
  expect(state.reclaim).not.toHaveBeenCalled();
  await userEvent.click(button("Reclaim"));
  await userEvent.click(button("Reclaim now"));
  expect(state.reclaim).toHaveBeenCalledExactlyOnceWith({ environmentId, input: {} });
  await expect.element(button("Working…")).toBeDisabled();
  pending.resolve(Exit.void);
  await expect.element(button("Reclaim")).toBeEnabled();
  expect(notify).toHaveBeenCalledExactlyOnceWith({
    type: "success",
    title: "Database cleanup finished on Workstation.",
  });
});

it("reports an online failure, filters CLI fallbacks, and lets the user retry", async () => {
  using notify = vi.spyOn(toastManager, "add").mockReturnValue("test");
  await using screen = await show({ ...online, reclaimFailure: "disk busy" });
  expect(screen.container.textContent).toContain("The last attempt failed: disk busy");
  for (const reason of ["disk busy", "Stop the service and run: " + online.compactCommand]) {
    state.reclaim.mockResolvedValue(Exit.fail(new DatabaseReclaimError({ reason })));
    await userEvent.click(button("Reclaim"));
    await userEvent.click(button("Reclaim now"));
    await expect.element(button("Reclaim")).toBeEnabled();
    expect(notify).toHaveBeenLastCalledWith({
      type: "error",
      title: "Could not reclaim space on Workstation",
      description: reason === "disk busy" ? reason : "An error occurred.",
    });
  }
});

it.each(["next-start", "legacy"] as const)(
  "handles a pending conversion on a %s server",
  async (mode) => {
    using notify = vi.spyOn(toastManager, "add").mockReturnValue("test");
    await using screen = await show(mode === "legacy" ? legacy : { ...legacy, reclaimMode: mode });
    state.reclaim.mockResolvedValue(
      Exit.fail(
        new DatabaseReclaimError({
          reason:
            "Restart T3 Code to finish: at its next start the server reclaims the space and makes this database shrink on its own.",
        }),
      ),
    );
    await userEvent.click(button("Reclaim"));
    if (mode === "next-start") {
      await expect.poll(dialogText).toContain("the next time it starts");
      expect(document.body.textContent).not.toContain("Restart and reclaim");
    }
    expect(state.reclaim).not.toHaveBeenCalled();
    await userEvent.click(button(mode === "legacy" ? "Restart and reclaim" : "Prepare repair"));
    await expect.element(button("Restart required")).toBeDisabled();
    const title = "Restart the server on Workstation to finish reclaiming space.";
    expect(screen.container.textContent).toContain(title);
    expect(notify).toHaveBeenCalledExactlyOnceWith({ type: "info", title });
  },
);

it("warns that a server without an explicit online mode can restart, even on an incremental database", async () => {
  using _notify = vi.spyOn(toastManager, "add").mockReturnValue("test");
  await using _screen = await show({
    ...legacy,
    incrementalVacuumEnabled: true,
    canReclaimIncremental: true,
  });
  state.reclaim.mockResolvedValue(Exit.void);
  await userEvent.click(button("Reclaim"));
  await expect.poll(dialogText).toContain("Running agents stop");
  expect(state.reclaim).not.toHaveBeenCalled();
  await userEvent.click(button("Restart and reclaim"));
  await expect.element(button("Restarting…")).toBeDisabled();
});

it("offers no action or host command without permission", async () => {
  await using screen = await show(online, false);
  expect(screen.container.textContent).toContain("Ask an administrator");
  expect(screen.container.textContent).not.toMatch(/doctor|Copy command/);
  await expect.element(button("Reclaim")).not.toBeInTheDocument();
  try {
    await userEvent.click(button("Dismiss"));
    await expect.element(button("Dismiss")).not.toBeInTheDocument();
    expect(state.reclaim).not.toHaveBeenCalled();
  } finally {
    localStorage.removeItem("database-storage-notice-dismissed");
  }
});
