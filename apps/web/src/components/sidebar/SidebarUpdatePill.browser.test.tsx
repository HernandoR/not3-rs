import type { DesktopUpdateState } from "@t3tools/contracts";
import { describe, expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";

import "~/index.css";
import { act, render, stubGlobal } from "../../../test/render";
import { SidebarUpdatePill } from "./SidebarUpdatePill";
import type { UpdateEverythingRow, UpdateEverythingRun } from "./updateEverything.logic";
import type { useUpdateEverything } from "./useUpdateEverything";

const mocks = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  return {
    version: 0,
    isElectron: true,
    update: null as DesktopUpdateState | null,
    hasUpdates: false,
    run: vi.fn<ReturnType<typeof useUpdateEverything>["run"]>(),
    activeRun: null as UpdateEverythingRun | null,
    rows: [] as ReadonlyArray<UpdateEverythingRow>,
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    notify: () => {
      mocks.version += 1;
      for (const listener of listeners) listener();
    },
  };
});
vi.mock("../../state/desktopUpdate", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../state/desktopUpdate")>()),
  useDesktopUpdateState: (await import("react")).useSyncExternalStore.bind(
    null,
    mocks.subscribe,
    () => mocks.update,
  ),
}));
vi.mock("../../env", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../env")>()),
  get isElectron() {
    return mocks.isElectron;
  },
}));
vi.mock("./updateEverythingRun", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./updateEverythingRun")>()),
  useUpdateEverythingRun: () => mocks.activeRun,
  saveUpdateEverythingResult: vi.fn(),
}));
vi.mock("./useUpdateEverything", async () => {
  const { useSyncExternalStore } = await import("react");
  return {
    useUpdateEverything: () => {
      useSyncExternalStore(mocks.subscribe, () => mocks.version);
      return {
        hasUpdates: mocks.hasUpdates,
        run: mocks.run,
        summary: "Update everything",
        version: null,
        providerCount: 0,
        rows: mocks.rows,
        machines: [],
        restarts: [],
      };
    },
  };
});

function nightlyUpdate(releaseNotes: DesktopUpdateState["releaseNotes"]): DesktopUpdateState {
  return {
    enabled: true,
    status: "available",
    channel: "nightly",
    currentVersion: "0.0.50-nightly.1",
    hostArch: "arm64",
    appArch: "arm64",
    runningUnderArm64Translation: false,
    availableVersion: "0.0.50-nightly.2",
    downloadedVersion: null,
    releaseNotes,
    omittedReleaseCount: 0,
    downloadPercent: null,
    checkedAt: null,
    message: null,
    errorContext: null,
    canRetry: false,
  };
}

function setup(
  update: DesktopUpdateState | null,
  {
    isElectron = true,
    hasUpdates = false,
    rows = [],
  }: {
    isElectron?: boolean;
    hasUpdates?: boolean;
    rows?: ReadonlyArray<UpdateEverythingRow>;
  } = {},
) {
  mocks.isElectron = isElectron;
  mocks.update = update;
  mocks.hasUpdates = hasUpdates;
  mocks.run.mockReset().mockResolvedValue(undefined);
  mocks.activeRun = null;
  mocks.rows = rows;
}

describe("SidebarUpdatePill update everything", () => {
  it("keeps the confirmed local version when the download changes during a fleet run", async () => {
    const offer = nightlyUpdate([]);
    const replacement = {
      ...offer,
      status: "downloaded" as const,
      downloadedVersion: "0.0.50-nightly.3",
    };
    const installUpdate = vi.fn(async () => ({
      accepted: true,
      completed: true,
      state: replacement,
    }));
    using _bridge = stubGlobal("desktopBridge", { installUpdate, onUpdateState: () => () => {} });
    setup(offer, {
      hasUpdates: true,
      rows: [
        { environmentId: null, label: "Local", app: "this-app", skipped: null, providers: [] },
      ],
    });
    await using screen = await render(<SidebarUpdatePill />);
    await userEvent.click(screen.getByRole("button", { name: "Update everything" }));
    await expect.element(page.getByText(/to v0\.0\.50-nightly\.2/)).toBeVisible();
    await userEvent.click(page.getByRole("button", { name: "Update", exact: true }));
    await act(() => {
      mocks.update = replacement;
      mocks.notify();
    });
    await mocks.run.mock.calls[0]![0].installLocal!(vi.fn());
    expect(installUpdate).toHaveBeenCalledWith(offer.availableVersion);
  });

  it("pins a deferred fleet restart to the downloaded version even when a newer offer exists", async () => {
    const update = {
      ...nightlyUpdate([]),
      status: "downloaded" as const,
      downloadedVersion: "0.0.50-nightly.2",
      availableVersion: "0.0.50-nightly.3",
    };
    const installUpdate = vi.fn(async () => ({ accepted: true, completed: true, state: update }));
    using _bridge = stubGlobal("desktopBridge", { installUpdate, onUpdateState: () => () => {} });
    setup(update);
    mocks.activeRun = { localVersion: null, phase: "servers", restartAt: null, machines: [] };
    await using screen = await render(<SidebarUpdatePill />);
    await userEvent.click(screen.getByRole("button", { name: "0 of 0 updated" }));
    await userEvent.click(page.getByRole("button", { name: "Restart to update" }));
    expect(installUpdate).toHaveBeenCalledWith(update.downloadedVersion);
  });

  it("checks this app too when it has no update on offer", async () => {
    const upToDate: DesktopUpdateState = {
      ...nightlyUpdate([]),
      status: "up-to-date",
      availableVersion: null,
    };
    const checkForUpdate = vi.fn(async () => ({ checked: true, state: upToDate }));
    using _bridge = stubGlobal("desktopBridge", { checkForUpdate });
    setup(upToDate, { hasUpdates: true });
    await using screen = await render(<SidebarUpdatePill />);
    await userEvent.click(screen.getByRole("button", { name: "Update everything" }));

    await expect.element(page.getByRole("button", { name: "Cancel" })).toBeVisible();
    expect(checkForUpdate).toHaveBeenCalledOnce();
  });

  it("avoids an empty 0-machine table and disables Update when only skipped machines remain", async () => {
    setup(null, {
      hasUpdates: true,
      rows: [
        {
          environmentId: null,
          label: "Remote box",
          app: null,
          skipped: "not connected",
          providers: [],
        },
      ],
    });
    await using screen = await render(<SidebarUpdatePill />);
    await userEvent.click(screen.getByRole("button", { name: "Update everything" }));

    await expect.element(page.getByText("Nothing to update")).toBeVisible();
    await expect.element(page.getByText("1 skipped")).toBeVisible();
    await expect.element(page.getByText("Update 0 machines?")).not.toBeInTheDocument();
    await expect.element(page.getByRole("table")).not.toBeInTheDocument();
    await expect.element(page.getByRole("button", { name: "Update", exact: true })).toBeDisabled();
  });
});
