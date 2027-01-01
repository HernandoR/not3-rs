import type { ScopedThreadRef } from '@t3tools/contracts'
import { listen as listenToTauri } from '@tauri-apps/api/event'

import { commands } from './bindings.ts'
import { BRIDGE_EVENTS, createDesktopBridge, type Listen } from './bridge.ts'
import { importLegacyLocalStorage } from './legacyLocalStorage.ts'
import { installQuitShortcut } from './quitShortcut.ts'
import { SnapshotStore, type BridgeSnapshot } from './snapshot.ts'
import { installWindowControls } from './windowControls.ts'
import { installWindowDrag } from './windowDrag.ts'

/** What the shell's initialization script passes to `install`. */
export interface BridgeBoot {
  readonly threadWindow?: ScopedThreadRef
  readonly snapshot: BridgeSnapshot
  /** The app's own origins; any other page (an external site, a preview) gets no bridge. */
  readonly allowedOrigins: readonly string[]
  /** Electron Not3's web storage, on the launch that imports it. */
  readonly legacyLocalStorage?: Readonly<Record<string, string>>
}

function completeLegacyImport(): void {
  commands.completeLegacyImport().then(
    result => {
      if (result.status === 'error')
        console.warn('Could not record the Electron import', result.error)
    },
    (error: unknown) =>
      console.warn('Could not record the Electron import', error)
  )
}

/** Subscribes now and returns an unsubscribe that also works before Tauri confirms the listener. */
const listen: Listen = (event, handler) => {
  let stopped = false
  let unlisten: (() => void) | undefined
  listenToTauri<Parameters<typeof handler>[0]>(event, message =>
    handler(message.payload)
  ).then(
    stop => {
      if (stopped) stop()
      else unlisten = stop
    },
    (error: unknown) => console.warn(`Could not listen for ${event}`, error)
  )
  return () => {
    stopped = true
    unlisten?.()
  }
}

// Blink pastes the PRIMARY selection on a middle-click mouseup unless it is default-prevented.
// The setting is read on each click: the shell detects it after the window's boot snapshot.
function blockPrimaryPaste(snapshot: SnapshotStore): void {
  window.addEventListener(
    'mouseup',
    event => {
      if (event.button === 1 && !snapshot.current.primaryPasteEnabled)
        event.preventDefault()
    },
    true
  )
}

export function install(boot: BridgeBoot): void {
  if (!boot.allowedOrigins.includes(window.location.origin)) return
  // Before any app script reads localStorage.
  if (boot.threadWindow) {
    // The bootstrap owns the route. A reload returns to the same scoped thread.
    const { environmentId, threadId } = boot.threadWindow
    window.history.replaceState(
      null,
      '',
      `#/${encodeURIComponent(environmentId)}/${encodeURIComponent(threadId)}`
    )
  } else if (boot.legacyLocalStorage) {
    importLegacyLocalStorage(boot.legacyLocalStorage, {
      local: window.localStorage,
      session: window.sessionStorage,
      complete: completeLegacyImport,
    })
  }
  const snapshot = new SnapshotStore(boot.snapshot)
  listen<BridgeSnapshot>(BRIDGE_EVENTS.snapshot, next => snapshot.replace(next))
  // A reload runs the script with the snapshot taken at window creation, so ask for the current one.
  commands.getBridgeSnapshot().then(
    (current: BridgeSnapshot) => snapshot.replace(current),
    (error: unknown) =>
      console.warn('Could not refresh the desktop bridge snapshot', error)
  )
  blockPrimaryPaste(snapshot)
  // Only macOS hides the native title bar (see `create_main_window`); elsewhere the OS drags.
  if (!boot.threadWindow && boot.snapshot.clientPlatform === 'darwin') {
    installWindowDrag()
    installWindowControls(snapshot, () => commands.refreshWindowControls())
  } else if (!boot.threadWindow) {
    installQuitShortcut(key => {
      commands
        .quitKey(key)
        .catch((error: unknown) =>
          console.warn('Could not handle quit shortcut', error)
        )
    })
  }
  Object.defineProperty(window, 'desktopBridge', {
    value: createDesktopBridge({
      snapshot,
      listen,
      threadWindow: boot.threadWindow,
    }),
    enumerable: true,
  })
}
