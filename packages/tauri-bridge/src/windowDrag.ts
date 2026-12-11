import { getCurrentWindow } from '@tauri-apps/api/window'

// The web UI marks its title bar with Electron's `-webkit-app-region`, which WebKit ignores.
// These selectors mirror the rules in `apps/web/src/index.css` and the Tailwind utilities.
const DRAG = '.drag-region, [class*="[-webkit-app-region:drag]"]'
const NO_DRAG =
  'button, input, textarea, select, a, [class*="[-webkit-app-region:no-drag]"], ' +
  '[data-drag-region-clipped-no-drag]'

/** Whether a press on `target` drags the window: the nearest element that sets a region decides. */
export function startsWindowDrag(target: EventTarget | null): boolean {
  let element = target instanceof Element ? target : null
  while (element) {
    if (element.matches(NO_DRAG)) return false
    if (element.matches(DRAG)) return true
    element = element.parentElement
  }
  return false
}

export interface WindowDragActions {
  startDragging(): Promise<void>
  toggleMaximize(): Promise<void>
}

// Resolved per press: the window's metadata may not exist yet when the bridge installs.
const currentWindowActions: WindowDragActions = {
  startDragging: () => getCurrentWindow().startDragging(),
  toggleMaximize: () => getCurrentWindow().toggleMaximize(),
}

/** Drags the overlay title bar on macOS; a double-click zooms the window, as a native title bar does. */
export function installWindowDrag(
  actions: WindowDragActions = currentWindowActions
): void {
  window.addEventListener('mousedown', event => {
    if (event.button !== 0 || !startsWindowDrag(event.target)) return
    event.preventDefault()
    const action =
      event.detail === 2 ? actions.toggleMaximize() : actions.startDragging()
    action.catch((error: unknown) =>
      console.warn('Could not move the window', error)
    )
  })
}
