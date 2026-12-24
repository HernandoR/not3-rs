import type { Thread } from "../types";

// Adapted from the iOS split view in T3 Code v0.1.15 apps/mobile/src/lib/layout.ts.
// Measure the window, not the device: an iPad in Slide Over needs the phone stack.
export function sidebarWidth(width: number, height: number): number | null {
  if (width < 720 || height < 600) return null;
  return Math.min(380, Math.max(280, Math.round(width * 0.32)));
}

export function filterThreads(threads: readonly Thread[], query: string) {
  const needle = query.trim().toLowerCase();
  if (!needle) return threads;
  return threads.filter(
    ({ title, project }) =>
      title.toLowerCase().includes(needle) || project.toLowerCase().includes(needle),
  );
}

// A delivery acknowledgement may arrive after the user has switched threads or kept typing.
export function clearSentDraft(drafts: Map<string, string>, id: string, sent: string) {
  if (drafts.get(id) !== sent) return drafts;
  const remaining = new Map(drafts);
  remaining.delete(id);
  return remaining;
}
