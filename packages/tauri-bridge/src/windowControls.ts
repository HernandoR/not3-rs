import type { BridgeSnapshot } from './bindings.ts'
import type { SnapshotStore } from './snapshot.ts'

/**
 * The CSS variables the web UI's title bar reads (see `apps/web/src/index.css`):
 * the row height that centers it on the window buttons, and the zoom button's right edge.
 */
export const TITLEBAR_HEIGHT_VAR = '--desktop-titlebar-height'
export const CONTROLS_RIGHT_VAR = '--desktop-window-controls-right'

/** Marks the header row whose controls must line up with the window buttons. */
export const TITLEBAR_SELECTOR = '[data-window-titlebar]'

/** How far, in CSS pixels, a title bar control's center may sit from the buttons' center. */
const ALIGNMENT_TOLERANCE = 0.5

type ControlsSnapshot = Pick<
  BridgeSnapshot,
  'windowControls' | 'windowZoomFactor'
>

/**
 * The title bar variables for a snapshot, or `null` when no buttons sit over the page.
 * The shell measures in window points; the page zoom scales CSS pixels but not the buttons.
 */
export function titlebarVariables(
  snapshot: ControlsSnapshot
): Record<string, string> | null {
  const controls = snapshot.windowControls
  if (!controls) return null
  const zoom = snapshot.windowZoomFactor > 0 ? snapshot.windowZoomFactor : 1
  return {
    [TITLEBAR_HEIGHT_VAR]: `${(2 * controls.centerY) / zoom}px`,
    [CONTROLS_RIGHT_VAR]: `${controls.right / zoom}px`,
  }
}

/** Sets the variables on `root`, or removes them so the UI's defaults apply. */
export function applyTitlebarVariables(
  root: HTMLElement,
  variables: Record<string, string> | null
): void {
  for (const name of [TITLEBAR_HEIGHT_VAR, CONTROLS_RIGHT_VAR]) {
    const value = variables?.[name]
    if (value) root.style.setProperty(name, value)
    else root.style.removeProperty(name)
  }
}

export interface Misalignment {
  readonly element: Element
  /** The control's center minus the buttons' center, in CSS pixels. */
  readonly offset: number
}

/** The visible title bar controls whose vertical center is off the buttons' center. */
export function findMisalignedControls(
  root: ParentNode,
  snapshot: ControlsSnapshot
): Misalignment[] {
  const controls = snapshot.windowControls
  if (!controls) return []
  const zoom = snapshot.windowZoomFactor > 0 ? snapshot.windowZoomFactor : 1
  const expected = controls.centerY / zoom
  const found: Misalignment[] = []
  for (const element of root.querySelectorAll(
    `${TITLEBAR_SELECTOR} :is(button, a)`
  )) {
    const rect = element.getBoundingClientRect()
    if (rect.width === 0 || rect.height === 0) continue
    const offset = rect.top + rect.height / 2 - expected
    if (Math.abs(offset) > ALIGNMENT_TOLERANCE) found.push({ element, offset })
  }
  return found
}

function warnIfMisaligned(snapshot: ControlsSnapshot): void {
  for (const { element, offset } of findMisalignedControls(
    document,
    snapshot
  )) {
    console.warn(
      `Title bar control is ${offset.toFixed(1)}px off the window buttons' center`,
      element
    )
  }
}

/** Checks the alignment after layout, once the title bar exists. */
function checkAlignmentOnceRendered(snapshot: ControlsSnapshot): void {
  if (!snapshot.windowControls) return
  const check = () =>
    requestAnimationFrame(() =>
      requestAnimationFrame(() => warnIfMisaligned(snapshot))
    )
  if (document.querySelector(TITLEBAR_SELECTOR)) {
    check()
    return
  }
  const observer = new MutationObserver(() => {
    if (!document.querySelector(TITLEBAR_SELECTOR)) return
    observer.disconnect()
    check()
  })
  observer.observe(document.documentElement, { childList: true, subtree: true })
}

/**
 * Keeps the title bar variables in step with the measured window buttons, and asks the shell to
 * measure once the page has loaded: macOS places the buttons on the window's first draw, after
 * the initialization script's snapshot was taken.
 */
export function installWindowControls(
  snapshot: SnapshotStore,
  refresh: () => Promise<unknown>
): void {
  const apply = (current: ControlsSnapshot) => {
    applyTitlebarVariables(document.documentElement, titlebarVariables(current))
    checkAlignmentOnceRendered(current)
  }
  apply(snapshot.current)
  snapshot.subscribe((next, previous) => {
    if (
      next.windowControls?.centerY !== previous.windowControls?.centerY ||
      next.windowControls?.right !== previous.windowControls?.right ||
      next.windowZoomFactor !== previous.windowZoomFactor
    )
      apply(next)
  })
  window.addEventListener(
    'load',
    () => {
      refresh().catch((error: unknown) =>
        console.warn('Could not measure the window buttons', error)
      )
    },
    { once: true }
  )
}
