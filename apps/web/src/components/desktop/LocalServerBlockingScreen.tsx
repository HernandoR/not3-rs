import type { DesktopLocalServerState } from "@t3tools/contracts";
import { BRAND_NAME } from "@t3tools/shared/brand";
import { useGT } from "gt-react";
import { useSyncExternalStore } from "react";

import { FeedbackDraft } from "../FeedbackDraft";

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
    gt`Another app is using your ${{ brand }} data, such as the Electron version of ${{ brand }}. Quit it, then restart ${{ brand }}.`;
  let message: string;
  if (state.state === "blocked") {
    const outcome = state.outcome;
    switch (outcome.kind) {
      case "ownedByOther":
        message = ownedByOther();
        break;
      case "migrationMismatch":
        if (outcome.found === outcome.pinned) {
          message = gt`Your ${{ brand }} database is at migration ${{ found: outcome.found }}, but its migration history does not match this release. No data was changed.`;
        } else if (outcome.electronRelease === null) {
          message = gt`Your ${{ brand }} database is at migration ${{ found: outcome.found }}. This release uses migration ${{ pinned: outcome.pinned }} and cannot safely open this database. No data was changed.`;
        } else {
          message = gt`Your ${{ brand }} data is at database migration ${{ found: outcome.found }}, but this version opens only migration ${{ pinned: outcome.pinned }}. No data was changed. Open it with ${{ brand }} ${{ release: outcome.electronRelease }} (Electron) instead.`;
        }
        break;
      case "v1Only":
        message = gt`Your ${{ brand }} data is from an older version that this app cannot open. No data was changed.`;
        break;
      case "backupFailed":
        message = gt`${{ brand }} could not back up your database, so it did not start the server. ${{ error: outcome.error }}`;
        break;
    }
  } else {
    const reason = state.reason;
    switch (reason.kind) {
      case "homeOwned":
        message = ownedByOther();
        break;
      case "managedPolicy":
        message = gt`A managed policy file stopped the local server from starting.`;
        break;
      case "restartsExhausted":
        message = gt`The local server stopped unexpectedly and did not restart.`;
        break;
      case "portConflict":
        message = gt`Port ${{ port: reason.port }} is in use by another program, so the local server could not start.`;
        break;
      case "spawnFailed":
        message = gt`The local server could not be started. ${{ error: reason.error }}`;
        break;
      case "migrationFailed":
        message = gt`${{ brand }} could not upgrade your database from migration ${{ from: reason.from }} to ${{ to: reason.to }}. Your data from before the upgrade is copied to ${{ backup: reason.backup }}. Restart ${{ brand }} to try again.`;
        break;
    }
  }

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="local-server-blocking-title"
      className="fixed inset-0 z-1000 flex justify-center overflow-y-auto scrollbar-gutter-both bg-background p-4 sm:p-8"
    >
      <div className="my-auto flex w-full min-w-0 max-w-lg flex-col gap-3 text-center">
        <h1 id="local-server-blocking-title" className="text-lg font-semibold text-foreground">
          {gt`${{ brand }} could not start its local server`}
        </h1>
        <p className="text-sm text-muted-foreground [overflow-wrap:anywhere] select-text">
          {message}
        </p>
        <details className="mt-2 rounded-lg border text-start">
          <summary className="cursor-pointer px-3 py-2 text-sm font-medium sm:px-4">{gt`Feedback`}</summary>
          <p className="px-3 text-xs text-muted-foreground sm:px-4">{gt`Opening the link sends the preview to GitHub and may save it in browser history. The issue becomes public only when you submit it.`}</p>
          <FeedbackDraft startupFailed />
        </details>
      </div>
    </div>
  );
}
