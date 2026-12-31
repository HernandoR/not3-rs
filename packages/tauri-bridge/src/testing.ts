import type { BridgeSnapshot } from './snapshot.ts'

export function makeSnapshot(
  overrides: Partial<BridgeSnapshot> = {}
): BridgeSnapshot {
  return {
    revision: 0,
    clientPlatform: 'linux',
    appBranding: {
      baseName: 'Not3 Code',
      stageLabel: 'Dev',
      displayName: 'Not3 Code (Dev)',
    },
    systemLocale: 'en-US',
    preferredSystemLanguages: ['en-US'],
    primaryPasteEnabled: true,
    threadWindows: [],
    windowFullscreen: false,
    windowControls: null,
    windowZoomFactor: 1,
    language: null,
    credentialStoreUnavailable: false,
    localEnvironmentEnabled: true,
    relayTelemetryEnabled: false,
    localEnvironmentBootstraps: [],
    localServer: { state: 'preflight' },
    ...overrides,
  }
}
