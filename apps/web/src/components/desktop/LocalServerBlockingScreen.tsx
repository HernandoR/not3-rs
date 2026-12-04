import type { DesktopLocalServerState } from "@t3tools/contracts";
import { BRAND_NAME } from "@t3tools/shared/brand";
import { useGT } from "gt-react";
import { useSyncExternalStore } from "react";

const subscribe = (listener: () => void) =>
  window.desktopBridge?.onLocalServerStateChange?.(listener) ?? (() => {});
const readState = (): DesktopLocalServerState | null =>
  window.desktopBridge?.getLocalServerState?.() ?? null;

/**
 * Covers the window when the desktop shell refused to start its local server on the data folder,
 * or the server stopped for good: nothing else in the app can work without it.
 */
export function LocalServerBlockingScreen() {
  const state = useSyncExternalStore(subscribe, readState, () => null);
  const gt = useGT();
  if (state === null || (state.state !== "blocked" && state.state !== "failed")) return null;

  const brand = BRAND_NAME;
  const ownedByOther = () =>
    gt(
      "Another app is using your {brand} data, such as the Electron version of {brand}. Quit it, then restart {brand}.",
      { brand },
    );
  let message: string;
  if (state.state === "blocked") {
    const outcome = state.outcome;
    switch (outcome.kind) {
      case "ownedByOther":
        message = ownedByOther();
        break;
      case "migrationMismatch":
        message =
          outcome.electronRelease === null
            ? gt(
                "Your {brand} data is at database migration {found}, but this version opens only migration {pinned}. No data was changed.",
                { brand, found: outcome.found, pinned: outcome.pinned },
              )
            : gt(
                "Your {brand} data is at database migration {found}, but this version opens only migration {pinned}. No data was changed. Open it with {brand} {release} (Electron) instead.",
                {
                  brand,
                  found: outcome.found,
                  pinned: outcome.pinned,
                  release: outcome.electronRelease,
                },
              );
        break;
      case "v1Only":
        message = gt(
          "Your {brand} data is from an older version that this app cannot open. No data was changed.",
          { brand },
        );
        break;
      case "backupFailed":
        message = gt(
          "{brand} could not back up your database, so it did not start the server. {error}",
          { brand, error: outcome.error },
        );
        break;
    }
  } else {
    const reason = state.reason;
    switch (reason.kind) {
      case "homeOwned":
        message = ownedByOther();
        break;
      case "managedPolicy":
        message = gt("A managed policy file stopped the local server from starting.");
        break;
      case "restartsExhausted":
        message = gt("The local server stopped unexpectedly and did not restart.");
        break;
      case "portConflict":
        message = gt(
          "Port {port} is in use by another program, so the local server could not start.",
          { port: reason.port },
        );
        break;
      case "spawnFailed":
        message = gt("The local server could not be started. {error}", { error: reason.error });
        break;
    }
  }

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="local-server-blocking-title"
      className="fixed inset-0 z-1000 flex items-center justify-center bg-background p-8"
    >
      <div className="flex max-w-lg flex-col gap-3 text-center">
        <h1 id="local-server-blocking-title" className="text-lg font-semibold text-foreground">
          {gt("{brand} could not start its local server", { brand })}
        </h1>
        <p className="text-sm text-muted-foreground">{message}</p>
      </div>
    </div>
  );
}
