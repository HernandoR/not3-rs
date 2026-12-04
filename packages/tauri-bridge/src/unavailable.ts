import type {
  DesktopAppleSpeechResult,
  DesktopBridge,
  DesktopSnapShotState,
} from '@t3tools/contracts'

export class BridgeMethodNotImplementedError extends Error {
  readonly _tag = 'BridgeMethodNotImplementedError'
  readonly group: string
  readonly method: string

  constructor(group: string, method: string) {
    super(
      `${method} (${group}) is not available in this build of the desktop app.`
    )
    this.name = 'BridgeMethodNotImplementedError'
    this.group = group
    this.method = method
  }
}

export const notImplemented =
  (group: string, method: string) =>
  (..._args: readonly unknown[]): Promise<never> =>
    Promise.reject(new BridgeMethodNotImplementedError(group, method))

const UNAVAILABLE_SNAP_SHOT_STATE: DesktopSnapShotState = {
  mode: 'unavailable',
  shortcut: { kind: 'both-shift-keys' },
  shortcutRegistered: false,
  shortcutMessage: null,
  message: null,
}

const UNAVAILABLE_SPEECH: DesktopAppleSpeechResult = {
  ok: false,
  code: 'unavailable',
}

type SnapShotMethods = Pick<
  DesktopBridge,
  | 'requestSnapShotPermissions'
  | 'getSnapShotState'
  | 'setupSnapShot'
  | 'previewSnapShotConfig'
  | 'applySnapShotConfig'
  | 'checkSnapShotShortcut'
  | 'setSnapShotShortcutSuppressed'
  | 'listPendingSnapShots'
  | 'readSnapShot'
  | 'setSnapShotAnimationDestination'
  | 'dismissSnapShotAnimation'
  | 'acknowledgeSnapShot'
  | 'onSnapShotEvent'
>

export const unavailableSnapShot: SnapShotMethods = {
  getSnapShotState: () => Promise.resolve(UNAVAILABLE_SNAP_SHOT_STATE),
  listPendingSnapShots: () => Promise.resolve([]),
  onSnapShotEvent: () => () => undefined,
  setSnapShotShortcutSuppressed: () => Promise.resolve(),
  checkSnapShotShortcut: () =>
    Promise.resolve({ available: false, message: null }),
  requestSnapShotPermissions: notImplemented(
    'snapShot',
    'requestSnapShotPermissions'
  ),
  setupSnapShot: notImplemented('snapShot', 'setupSnapShot'),
  previewSnapShotConfig: () => Promise.resolve(null),
  applySnapShotConfig: notImplemented('snapShot', 'applySnapShotConfig'),
  readSnapShot: notImplemented('snapShot', 'readSnapShot'),
  setSnapShotAnimationDestination: () => Promise.resolve(),
  dismissSnapShotAnimation: () => Promise.resolve(),
  acknowledgeSnapShot: () => Promise.resolve(),
}

export const unavailableAppleSpeech: NonNullable<DesktopBridge['appleSpeech']> =
  {
    supportedLocales: () => Promise.resolve([]),
    prepare: () => Promise.resolve(UNAVAILABLE_SPEECH),
    transcribe: () => Promise.resolve(UNAVAILABLE_SPEECH),
  }
