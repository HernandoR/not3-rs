import type {
  AuthAccessTokenResult,
  AuthSessionState,
  ClientSettings,
  ContextMenuItem,
  DesktopBridge,
  DesktopCliCommandState,
  DesktopDiscoveredSshHost,
  DesktopEnvironmentBootstrap,
  DesktopLocalServerState,
  DesktopMediaRead,
  DesktopPortForward,
  DesktopPreviewBridge,
  DesktopPreviewWebviewConfig,
  DesktopSshEnvironmentBootstrap,
  DesktopSshEnvironmentTarget,
  DesktopWslState,
  EditorId,
  ExecutionEnvironmentDescriptor,
  PreviewAnnotationSubmissionResult,
  PreviewCaptureFailureEncoded,
  ScopedThreadRef,
} from '@t3tools/contracts'
import { PROJECT_FAVICON_EXTENSIONS } from '@t3tools/shared/projectFavicon'

import {
  type BridgeSnapshot,
  commands,
  type ContextMenuItem as NativeContextMenuItem,
  type JsonValue,
  type MediaRead,
  type Result,
  type SshTarget,
  type TabAction,
} from './bindings.ts'
import type { SnapshotStore } from './snapshot.ts'
import { unavailableAppleSpeech, unavailableSnapShot } from './unavailable.ts'

/** Events the shell sends to the main webview. The Rust side emits the same names. */
export const BRIDGE_EVENTS = {
  snapshot: 'snapshot-updated',
  clientSettings: 'client-settings-changed',
  menuAction: 'menu-action',
  notificationBadgeClear: 'notification-badge-clear',
  webLinkOpen: 'web-link-open',
  appActivationRequest: 'app-activation-request',
  quitShortcut: 'quit-shortcut',
  trackpadScrollBegin: 'trackpad-scroll-begin',
  trackpadScrollEnd: 'trackpad-scroll-end',
  updateState: 'update-state',
  sshPasswordPrompt: 'ssh-password-prompt',
  sshPasswordPromptSettled: 'ssh-password-prompt-settled',
  sshHostKeyPrompt: 'ssh-host-key-prompt',
  sshHostKeyPromptSettled: 'ssh-host-key-prompt-settled',
  previewTunnelAccessRequest: 'preview-tunnel-access-request',
  previewPortForwards: 'preview-port-forwards',
  previewAnnotationVoice: 'preview-annotation-voice',
  previewRecordingInput: 'preview-recording-input',
  previewStateChange: 'preview-state-change',
  previewPointerEvent: 'preview-pointer-event',
  previewOpenLink: 'preview-open-link',
  previewFindResult: 'preview-find-result',
  dragEnter: 'tauri://drag-enter',
  dragDrop: 'tauri://drag-drop',
} as const

/** A target saved before host-key policies existed has none; Rust reads that as `strict`. */
function sshTarget(target: DesktopSshEnvironmentTarget): SshTarget {
  return { ...target, hostKeyPolicy: target.hostKeyPolicy ?? 'strict' }
}

/** The shell leaves an unset `databaseDir` out or sends null; the contract only omits it. */
function desktopSshTarget({
  databaseDir,
  ...target
}: SshTarget): DesktopSshEnvironmentTarget {
  return databaseDir == null ? target : { ...target, databaseDir }
}

export type Listen = <T>(
  event: string,
  handler: (payload: T) => void
) => () => void

export interface BridgeRuntime {
  readonly threadWindow?: ScopedThreadRef | undefined
  readonly snapshot: SnapshotStore
  readonly listen: Listen
}

/** A dropped file's name maps back to the path Tauri's native drag events reported for it. */
class DroppedPaths {
  #paths: readonly string[] = []

  remember(paths: readonly string[]): void {
    this.#paths = paths
  }

  pathFor(file: File): string {
    return (
      this.#paths.find(path => path.split(/[\\/]/).pop() === file.name) ?? ''
    )
  }
}

const isObject = (value: unknown): value is object =>
  typeof value === 'object' && value !== null

/** A command's error becomes a rejection. */
async function unwrap<T>(result: Promise<Result<T, string>>): Promise<T> {
  const settled = await result
  if (settled.status === 'error') throw new Error(settled.error)
  return settled.data
}

const done = async (result: Promise<Result<null, string>>): Promise<void> => {
  await unwrap(result)
}

function encodeBase64(data: Uint8Array): string {
  let binary = ''
  for (let index = 0; index < data.length; index += 0x8000) {
    binary += String.fromCharCode(...data.subarray(index, index + 0x8000))
  }
  return btoa(binary)
}

function decodeBase64(encoded: string): Uint8Array {
  const binary = atob(encoded)
  const data = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index++) {
    data[index] = binary.charCodeAt(index)
  }
  return data
}

function decodeMedia(read: MediaRead): DesktopMediaRead {
  return {
    status: read.status,
    mimeType: read.mimeType,
    data: decodeBase64(read.dataBase64),
  }
}

/** The shell leaves out an absent field rather than sending null. */
const cliState = async (
  result: Promise<Result<unknown, string>>
): Promise<DesktopCliCommandState> =>
  (await unwrap(result)) as DesktopCliCommandState

async function showContextMenu<T extends string>(
  items: readonly ContextMenuItem<T>[],
  position?: { x: number; y: number },
  source?: 'mouse' | 'keyboard'
): Promise<T | null> {
  // The shell reads the same fields; the readonly arrays only differ in type.
  const native = items as unknown as NativeContextMenuItem[]
  const picked = await unwrap(
    commands.showContextMenu(native, position ?? null, source ?? null)
  )
  return picked as T | null
}

/** `INCOGNITO_BROWSER_PROFILE_ID` in `@t3tools/contracts`, which this bundle does not load. */
const INCOGNITO_PROFILE_ID = 'incognito'

/** Electron's `<webview>` options; the shell builds its webviews itself and reads none. */
const PREVIEW_WEBVIEW_CONFIG: DesktopPreviewWebviewConfig = {
  partition: 'preview',
  webPreferences: '',
  preloadUrl: null,
}

const unavailableCapture = (
  stage: 'screenshot' | 'recording-start'
): PreviewCaptureFailureEncoded => ({
  _tag: 'PreviewCaptureFailure',
  reason: 'capture-unavailable',
  stage,
})

/** A preview feature the system webview cannot provide; `bridge-parity.md` lists them. */
const unsupported =
  (feature: string) =>
  (..._args: readonly unknown[]): Promise<never> =>
    Promise.reject(new Error(`${feature} is not available in this app.`))

const nothing = (..._args: readonly unknown[]): Promise<void> =>
  Promise.resolve()

/** Listeners for events whose payload is checked, and cast to the contract's type, here. */
function payloadListeners(listen: Listen) {
  const onSignal = (event: string) => (listener: () => void) =>
    listen(event, () => listener())
  const onObject =
    (event: string) =>
    <T>(listener: (payload: T) => void) =>
      listen<unknown>(event, payload => {
        if (isObject(payload)) listener(payload as T)
      })
  const onTabPayload =
    (event: string, key: 'event' | 'state') =>
    <T>(listener: (tabId: string, payload: T) => void) =>
      listen<{ tabId?: unknown; event?: unknown; state?: unknown }>(
        event,
        payload => {
          if (typeof payload.tabId === 'string' && isObject(payload[key])) {
            listener(payload.tabId, payload[key] as T)
          }
        }
      )
  return { onSignal, onObject, onTabPayload }
}

/**
 * Tabs of the user's own browsing, as child webviews the shell places over the UI. Agent
 * automation never comes here: it drives Ferrum's headless Chromium.
 */
export function createPreviewBridge(listen: Listen): DesktopPreviewBridge {
  const { onObject, onTabPayload } = payloadListeners(listen)
  const action = (tabAction: TabAction) => (tabId: string) =>
    done(commands.previewTabAction(tabId, tabAction))
  return {
    setForwardedShortcuts: nothing,
    createTab: (tabId, defaults) =>
      done(
        commands.previewCreateTab(
          tabId,
          defaults?.zoomFactor ?? null,
          defaults?.colorScheme ?? null,
          defaults?.profileId === INCOGNITO_PROFILE_ID
        )
      ),
    closeTab: tabId => done(commands.previewCloseTab(tabId)),
    registerWebview: nothing,
    setBounds: (tabId, bounds) =>
      done(
        commands.previewSetBounds(
          tabId,
          bounds && {
            x: bounds.x,
            y: bounds.y,
            width: bounds.width,
            height: bounds.height,
          }
        )
      ),
    navigate: (tabId, url) => done(commands.previewNavigate(tabId, url)),
    goBack: action('goBack'),
    goForward: action('goForward'),
    refresh: action('refresh'),
    stopLoading: action('stopLoading'),
    zoomIn: action('zoomIn'),
    zoomOut: action('zoomOut'),
    resetZoom: action('resetZoom'),
    setZoomFactor: (tabId, zoomFactor) =>
      done(commands.previewSetZoomFactor(tabId, zoomFactor)),
    hardReload: action('hardReload'),
    setColorScheme: (tabId, colorScheme) =>
      done(commands.previewSetColorScheme(tabId, colorScheme)),
    setAudioMuted: (tabId, audioMuted) =>
      done(commands.previewSetAudioMuted(tabId, audioMuted)),
    findInPage: (tabId, text, { forward, newSession }) =>
      done(commands.previewFindInPage(tabId, text, forward, newSession)),
    stopFindInPage: action('stopFind'),
    setShown: nothing,
    setCaptureDrawn: nothing,
    openDevTools: action('openDevTools'),
    clearCookies: () => done(commands.previewClearData('cookies')),
    clearCache: () => done(commands.previewClearData('cache')),
    getPreviewConfig: () => Promise.resolve(PREVIEW_WEBVIEW_CONFIG),
    onTunnelAccessRequest: onObject(BRIDGE_EVENTS.previewTunnelAccessRequest),
    resolveTunnelAccess: nothing,
    forwardPort: async (environmentId, remotePort) =>
      (await unwrap(
        commands.previewForwardPort(environmentId, remotePort)
      )) as DesktopPortForward,
    stopPortForward: (environmentId, remotePort) =>
      done(commands.previewStopPortForward(environmentId, remotePort)),
    listPortForwards: async () =>
      (await unwrap(
        commands.previewListPortForwards()
      )) as DesktopPortForward[],
    sharesLoopback: environmentId =>
      unwrap(commands.previewSharesLoopback(environmentId)),
    onPortForwards: listener =>
      listen(BRIDGE_EVENTS.previewPortForwards, forwards => {
        if (Array.isArray(forwards)) listener(forwards)
      }),
    listBrowserImportSources: () => Promise.resolve([]),
    importBrowserCookies: unsupported('Importing browser cookies'),
    setAnnotationTheme: nothing,
    setAnnotationSendEnabled: nothing,
    annotationVoice: {
      onEvent: onTabPayload(BRIDGE_EVENTS.previewAnnotationVoice, 'event'),
      update: nothing,
    },
    pickElement: async tabId =>
      (await unwrap(
        commands.previewPickElement(tabId)
      )) as PreviewAnnotationSubmissionResult | null,
    cancelPickElement: action('cancelPick'),
    captureScreenshot: () => Promise.resolve(unavailableCapture('screenshot')),
    revealArtifact: path => done(commands.previewRevealArtifact(path)),
    copyArtifactToClipboard: path =>
      done(commands.previewCopyArtifactToClipboard(path)),
    readArtifact: async (artifactId, maxBytes) =>
      decodeBase64(
        await unwrap(commands.previewReadArtifact(artifactId, maxBytes))
      ),
    pictureInPicture: {
      open: tabId => done(commands.previewPictureInPictureOpen(tabId)),
      close: tabId => done(commands.previewPictureInPictureClose(tabId)),
    },
    recording: {
      onInput: onObject(BRIDGE_EVENTS.previewRecordingInput),
      startScreencast: () =>
        Promise.resolve(unavailableCapture('recording-start')),
      stopScreencast: nothing,
      save: (tabId, mimeType, data) =>
        unwrap(
          commands.previewRecordingSave(tabId, mimeType, encodeBase64(data))
        ),
    },
    onStateChange: onTabPayload(BRIDGE_EVENTS.previewStateChange, 'state'),
    onPointerEvent: onObject(BRIDGE_EVENTS.previewPointerEvent),
    onOpenLink: onObject(BRIDGE_EVENTS.previewOpenLink),
    onFindResult: onObject(BRIDGE_EVENTS.previewFindResult),
  }
}

/**
 * `window.desktopBridge` over the shell's commands and events. `Required` makes the type check
 * fail when the contract gains a method this object does not provide.
 */
export function createDesktopBridge({
  threadWindow,
  snapshot,
  listen,
}: BridgeRuntime): Required<DesktopBridge> {
  const dropped = new DroppedPaths()
  const rememberDropped = (payload: { paths?: unknown }) => {
    if (Array.isArray(payload.paths))
      dropped.remember(payload.paths as string[])
  }
  listen(BRIDGE_EVENTS.dragEnter, rememberDropped)
  listen(BRIDGE_EVENTS.dragDrop, rememberDropped)

  const onSnapshotField =
    <T>(select: (current: BridgeSnapshot) => T) =>
    (listener: (value: T) => void) =>
      snapshot.subscribe((next, previous) => {
        if (select(next) !== select(previous)) listener(select(next))
      })

  const { onSignal, onObject } = payloadListeners(listen)

  return {
    // Synchronous getters, from the snapshot.
    getThreadWindow: () => threadWindow ?? null,
    getOpenThreadWindows: () =>
      snapshot.current.threadWindows as ScopedThreadRef[],
    onThreadWindowsChange: onSnapshotField(
      current => current.threadWindows as ScopedThreadRef[]
    ),
    showThreadWindow: ({ environmentId, threadId }, detached) =>
      done(commands.showThreadWindow(environmentId, threadId, detached)),
    getAppBranding: () =>
      snapshot.current.appBranding as ReturnType<
        DesktopBridge['getAppBranding']
      >,
    getRelayTelemetryEnabled: () => snapshot.current.relayTelemetryEnabled,
    getClientPlatform: () => snapshot.current.clientPlatform,
    getSystemLocale: () => snapshot.current.systemLocale,
    getPreferredSystemLanguages: () =>
      snapshot.current.preferredSystemLanguages,
    getPrimaryPasteEnabled: () => snapshot.current.primaryPasteEnabled,
    getWindowFullscreenState: () => snapshot.current.windowFullscreen,
    getLocalEnvironmentEnabled: () => snapshot.current.localEnvironmentEnabled,
    getLocalEnvironmentBootstraps: () =>
      snapshot.current
        .localEnvironmentBootstraps as readonly DesktopEnvironmentBootstrap[],
    getLocalServerState: () =>
      snapshot.current.localServer as DesktopLocalServerState,
    onLocalServerStateChange: onSnapshotField(
      current => current.localServer as DesktopLocalServerState
    ),
    getSavedLanguage: () => snapshot.current.language,
    getCredentialStoreUnavailable: () =>
      snapshot.current.credentialStoreUnavailable,
    onCredentialStoreUnavailableChange: onSnapshotField(
      current => current.credentialStoreUnavailable
    ),
    onWindowFullscreenStateChange: onSnapshotField(
      current => current.windowFullscreen
    ),
    getWindowZoomFactor: () => snapshot.current.windowZoomFactor,
    getPathForFile: file => dropped.pathFor(file),

    // window
    getDatabaseMigrationProgress: () =>
      unwrap(commands.getDatabaseMigrationProgress()),
    getLocalEnvironmentBearerToken: () =>
      unwrap(commands.getLocalEnvironmentBearerToken()),
    // Chromium's separate audio process does not exist in the system webview.
    restartAudioService: () => Promise.resolve(false),
    // Boot and theme hooks also run in detached renderers. Only the primary
    // renderer owns the main window and process-wide appearance and badges.
    revealWindow: () =>
      threadWindow ? Promise.resolve() : commands.revealWindow(),
    pickFolder: options => unwrap(commands.pickFolder(options ?? null)),
    toLocalBackendPath: (backendId, windowsPath) =>
      unwrap(commands.toLocalBackendPath(backendId, windowsPath)),
    pickProjectFavicon: initialPath =>
      unwrap(
        commands.pickProjectFavicon(initialPath ?? null, [
          ...PROJECT_FAVICON_EXTENSIONS,
        ])
      ),
    pickThemeFiles: () => unwrap(commands.pickThemeFiles()),
    setTheme: theme =>
      threadWindow ? Promise.resolve() : commands.setTheme(theme),
    showContextMenu,
    feedbackLog: () => commands.feedbackLog(),
    openExternal: url => commands.openExternal(url),
    readMedia: async url => {
      const read = await unwrap(commands.readMedia(url))
      return read === null ? null : decodeMedia(read)
    },
    openSystemSettings: pane => commands.openSystemSettings(pane),
    checkSystemPermission: pane => commands.checkSystemPermission(pane),
    probeRemoteEditors: async () =>
      (await unwrap(commands.probeRemoteEditors())) as EditorId[],
    pasteAsText: () => commands.pasteAsText(),
    copyFile: ({ name, data }) => commands.copyFile(name, encodeBase64(data)),
    writeClipboardPng: png =>
      done(commands.writeClipboardPng(encodeBase64(png))),
    onMenuAction: listener =>
      listen<unknown>(BRIDGE_EVENTS.menuAction, action => {
        if (typeof action === 'string') listener(action)
      }),
    onQuitShortcut: onObject(BRIDGE_EVENTS.quitShortcut),
    onTrackpadScrollBegin: onSignal(BRIDGE_EVENTS.trackpadScrollBegin),
    onTrackpadScrollEnd: onSignal(BRIDGE_EVENTS.trackpadScrollEnd),

    // localEnvironment
    setLocalEnvironmentEnabled: enabled =>
      done(commands.setLocalEnvironmentEnabled(enabled)),
    getHostEnvironmentId: () => unwrap(commands.getHostEnvironmentId()),

    // notificationBadge
    setNotificationBadge: ({ count, image }) =>
      threadWindow
        ? Promise.resolve()
        : done(commands.setNotificationBadge(count, image)),
    onNotificationBadgeClear: onSignal(BRIDGE_EVENTS.notificationBadgeClear),

    // fileDrag
    startFileDrag: ({ environmentId, path }) =>
      commands.startFileDrag(environmentId, path),

    // clientSettings
    // The shell writes only what this bridge saved, and the UI merges in the defaults.
    getClientSettings: () =>
      unwrap(commands.getClientSettings()) as Promise<ClientSettings | null>,
    onClientSettingsChange: onSignal(BRIDGE_EVENTS.clientSettings),
    setClientSettings: settings =>
      done(commands.setClientSettings(settings as unknown as JsonValue)),

    // connectionCatalog
    getConnectionCatalog: () => unwrap(commands.getConnectionCatalog()),
    setConnectionCatalog: (catalog, claim) =>
      unwrap(commands.setConnectionCatalog(catalog, claim ?? null)),

    // sshEnvironment
    discoverSshHosts: async () =>
      (await unwrap(
        commands.discoverSshHosts()
      )) as readonly DesktopDiscoveredSshHost[],
    resolveSshHost: async alias =>
      desktopSshTarget(await unwrap(commands.resolveSshHost(alias))),
    ensureSshEnvironment: async (target, options) =>
      (await unwrap(
        commands.ensureSshEnvironment(
          sshTarget(target),
          options?.issuePairingToken === true,
          options?.claimTunnel === true
        )
      )) as DesktopSshEnvironmentBootstrap,
    releaseSshTunnelClaim: claim => done(commands.releaseSshTunnelClaim(claim)),
    disconnectSshEnvironment: target =>
      done(commands.disconnectSshEnvironment(sshTarget(target))),
    fetchSshEnvironmentDescriptor: async httpBaseUrl =>
      (await unwrap(
        commands.fetchSshEnvironmentDescriptor(httpBaseUrl)
      )) as unknown as ExecutionEnvironmentDescriptor,
    bootstrapSshBearerSession: async (httpBaseUrl, credential) =>
      (await unwrap(
        commands.bootstrapSshBearerSession(httpBaseUrl, credential)
      )) as unknown as AuthAccessTokenResult,
    fetchSshSessionState: async (httpBaseUrl, bearerToken) =>
      (await unwrap(
        commands.fetchSshSessionState(httpBaseUrl, bearerToken)
      )) as unknown as AuthSessionState,
    onSshPasswordPrompt: onObject(BRIDGE_EVENTS.sshPasswordPrompt),
    onSshPasswordPromptSettled: listener =>
      listen<unknown>(BRIDGE_EVENTS.sshPasswordPromptSettled, requestId => {
        if (typeof requestId === 'string') listener(requestId)
      }),
    resolveSshPasswordPrompt: (requestId, password) =>
      done(commands.resolveSshPasswordPrompt(requestId, password)),
    onSshHostKeyPrompt: onObject(BRIDGE_EVENTS.sshHostKeyPrompt),
    onSshHostKeyPromptSettled: listener =>
      listen<unknown>(BRIDGE_EVENTS.sshHostKeyPromptSettled, requestId => {
        if (typeof requestId === 'string') listener(requestId)
      }),
    resolveSshHostKeyPrompt: (requestId, trust) =>
      done(commands.resolveSshHostKeyPrompt(requestId, trust)),

    // serverExposure
    getServerExposureState: () => unwrap(commands.getServerExposureState()),
    setServerExposureMode: mode => unwrap(commands.setServerExposureMode(mode)),
    getPrivateNetworkHosts: () => unwrap(commands.getPrivateNetworkHosts()),
    setPrivateNetworkHosts: hosts =>
      unwrap(commands.setPrivateNetworkHosts(hosts)),
    getAdvertisedEndpoints: () => unwrap(commands.getAdvertisedEndpoints()),

    // wsl
    getWslState: async () =>
      (await unwrap(commands.getWslState())) as DesktopWslState,
    setWslBackendEnabled: async enabled =>
      (await unwrap(commands.setWslBackendEnabled(enabled))) as DesktopWslState,
    setWslDistro: async distro =>
      (await unwrap(commands.setWslDistro(distro))) as DesktopWslState,
    setWslOnly: async enabled =>
      (await unwrap(commands.setWslOnly(enabled))) as DesktopWslState,

    // updates
    getUpdateState: () => unwrap(commands.getUpdateState()),
    setUpdateChannel: (channel, minimumVersion) =>
      unwrap(commands.setUpdateChannel(channel, minimumVersion ?? null)),
    checkForUpdate: () => unwrap(commands.checkForUpdate()),
    downloadUpdate: () => unwrap(commands.downloadUpdate()),
    installUpdate: expectedVersion =>
      unwrap(commands.installUpdate(expectedVersion ?? null)),
    onUpdateState: onObject(BRIDGE_EVENTS.updateState),

    // cliCommand
    cliCommand: {
      getState: () => cliState(commands.cliCommandGetState()),
      install: () => cliState(commands.cliCommandInstall()),
      uninstall: () => cliState(commands.cliCommandUninstall()),
      addToPath: () => cliState(commands.cliCommandAddToPath()),
    },

    // webLinks
    webLinks: {
      setReady: ready => commands.webLinksSetReady(ready),
      onOpen: listener =>
        listen<unknown>(BRIDGE_EVENTS.webLinkOpen, url => {
          if (typeof url === 'string') listener(url)
        }),
    },

    // appActivation
    appActivation: {
      setReady: ready => commands.appActivationSetReady(ready),
      complete: response => commands.appActivationComplete(response),
      onRequest: onObject(BRIDGE_EVENTS.appActivationRequest),
    },

    // providerAuth
    receiveProviderAuthCallback: authorizationUrl =>
      unwrap(commands.receiveProviderAuthCallback(authorizationUrl)),
    cancelProviderAuthCallback: authorizationUrl =>
      done(commands.cancelProviderAuthCallback(authorizationUrl)),

    preview: createPreviewBridge(listen),
    ...unavailableSnapShot,
    appleSpeech: unavailableAppleSpeech,
  }
}
