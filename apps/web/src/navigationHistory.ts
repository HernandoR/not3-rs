import { useSyncExternalStore } from "react";

export type HistoryDirection = "back" | "forward";

// Some WebKit builds lack the Navigation API. Without it there is no entry list to read, so
// history controls stay enabled and navigateHistory() still goes back and forward.
export function subscribeToNavigationHistory(onChange: () => void): () => void {
  if (!("navigation" in window)) return () => {};
  window.navigation.addEventListener("currententrychange", onChange);
  return () => window.navigation.removeEventListener("currententrychange", onChange);
}

export function canNavigateHistory(direction: HistoryDirection): boolean {
  if (!("navigation" in window)) return true;
  return direction === "back" ? window.navigation.canGoBack : window.navigation.canGoForward;
}

export function navigateHistory(direction: HistoryDirection) {
  if (direction === "back") window.history.back();
  else window.history.forward();
}

/** Only for Electron: the Navigation API is Chromium-only. */
export function useCanNavigateHistory(direction: HistoryDirection): boolean {
  return useSyncExternalStore(subscribeToNavigationHistory, () => canNavigateHistory(direction));
}
