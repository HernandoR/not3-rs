import type { DesktopPreviewBounds } from "@t3tools/contracts";

type Edges = Pick<DOMRect, "left" | "top" | "right" | "bottom">;

/**
 * Where the desktop places a tab's native webview: the page element's rect, clipped to its
 * panel. A native webview draws above the app, so the panel cannot clip it the way CSS clips an
 * element; `null` hides it.
 */
export function resolveNativeWebviewBounds(page: Edges, panel: Edges): DesktopPreviewBounds | null {
  const x = Math.max(page.left, panel.left);
  const y = Math.max(page.top, panel.top);
  const width = Math.min(page.right, panel.right) - x;
  const height = Math.min(page.bottom, panel.bottom) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}
