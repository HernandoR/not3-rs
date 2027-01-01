import type { ScopedThreadRef } from "@t3tools/contracts";
import { msg } from "gt-react";
import { useSyncExternalStore } from "react";

import { scopedThreadKey } from "@t3tools/client-runtime/environment";
import { countPreparingComposerImages } from "./components/chat/preparingComposerImages";
import {
  flushWindowComposerDrafts,
  hasUnpersistedWindowAttachments,
  restoreWindowComposerDraft,
} from "./composerDraftStore";
import { toastManager } from "./components/ui/toast";
import { m } from "./i18n/messages";

const desktop = () => (typeof window === "undefined" ? undefined : window.desktopBridge);

function sameThread(first: ScopedThreadRef, second: ScopedThreadRef) {
  return first.environmentId === second.environmentId && first.threadId === second.threadId;
}

export function isThreadWindow(): boolean {
  return desktop()?.getThreadWindow?.() != null;
}

function openWindows() {
  return desktop()?.getOpenThreadWindows?.() ?? [];
}

function isDetached(thread: ScopedThreadRef): boolean {
  return openWindows().some((other) => sameThread(thread, other));
}

export function threadWindowAction(
  thread: ScopedThreadRef,
  enabled: boolean,
): "open" | "return" | undefined {
  const bridge = desktop();
  if (!bridge?.showThreadWindow) return undefined;
  const own = bridge.getThreadWindow?.();
  if (own) return sameThread(own, thread) ? "return" : undefined;
  if (isDetached(thread)) return "return";
  return enabled ? "open" : undefined;
}

export async function showThreadWindow(thread: ScopedThreadRef, detached: boolean): Promise<void> {
  const bridge = desktop();
  if (!bridge?.showThreadWindow) return;
  try {
    if (isThreadWindow() || !isDetached(thread)) {
      if (
        countPreparingComposerImages(scopedThreadKey(thread)) > 0 ||
        hasUnpersistedWindowAttachments(thread)
      ) {
        toastManager.add({
          type: "error",
          title: m(
            msg("Draft attachment could not be saved locally and may be lost on navigation."),
          ),
          description: m(msg("Please try again.")),
        });
        return;
      }
    }
    // Give the new renderer a current draft before it reads shared storage.
    flushWindowComposerDrafts();
    await bridge.showThreadWindow(thread, detached);
  } catch {
    toastManager.add({
      type: "error",
      title: m(msg("Could not open the thread window")),
      description: m(msg("Please try again.")),
    });
  }
}

const subscribe = (notify: () => void) => desktop()?.onThreadWindowsChange?.(notify) ?? (() => {});

export function useThreadDetached(thread: ScopedThreadRef | null) {
  return useSyncExternalStore(
    subscribe,
    () => !isThreadWindow() && !!thread && isDetached(thread),
    () => false,
  );
}

/** The main window unmounts its editor while another window owns the draft.
 * Restore only that draft when it comes back, leaving other active edits alone. */
export function startThreadWindowTracking(): () => void {
  if (isThreadWindow()) return () => {};
  let previous = openWindows();
  return (
    desktop()?.onThreadWindowsChange?.((current) => {
      for (const thread of previous) {
        if (!current.some((other) => sameThread(thread, other))) restoreWindowComposerDraft(thread);
      }
      previous = current;
    }) ?? (() => {})
  );
}
