import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, describe, expect, it } from 'vite-plus/test'

import { BRIDGE_EVENTS, createDesktopBridge, type Listen } from './bridge.ts'
import { SnapshotStore, type BridgeSnapshot } from './snapshot.ts'
import { makeSnapshot } from './testing.ts'

/** An in-memory event bus standing in for Tauri's. */
function makeEvents() {
  const handlers = new Map<string, Set<(payload: unknown) => void>>()
  const listen: Listen = (event, handler) => {
    const set = handlers.get(event) ?? new Set()
    set.add(handler as (payload: unknown) => void)
    handlers.set(event, set)
    return () => set.delete(handler as (payload: unknown) => void)
  }
  const emit = (event: string, payload: unknown) => {
    for (const handler of handlers.get(event) ?? []) handler(payload)
  }
  return { listen, emit }
}

function makeBridge(initial: BridgeSnapshot) {
  const events = makeEvents()
  const snapshot = new SnapshotStore(initial)
  events.listen<BridgeSnapshot>(BRIDGE_EVENTS.snapshot, next =>
    snapshot.replace(next)
  )
  return {
    bridge: createDesktopBridge({ snapshot, listen: events.listen }),
    emit: events.emit,
  }
}

const primary = {
  id: 'primary',
  label: 'Local environment',
  runningDistro: null,
  httpBaseUrl: 'http://127.0.0.1:3773/',
  wsBaseUrl: 'ws://127.0.0.1:3773/',
  bootstrapToken: 'token',
}

afterEach(() => clearMocks())

describe('createDesktopBridge', () => {
  it("returns the snapshot's primary bootstrap synchronously", () => {
    const { bridge } = makeBridge(
      makeSnapshot({ localEnvironmentBootstraps: [primary] })
    )
    expect(bridge.getLocalEnvironmentBootstraps()).toEqual([primary])
  })

  it('answers later reads from a snapshot-updated event', () => {
    const { bridge, emit } = makeBridge(makeSnapshot())
    const seen: boolean[] = []
    bridge.onWindowFullscreenStateChange(fullscreen => seen.push(fullscreen))

    emit(
      BRIDGE_EVENTS.snapshot,
      makeSnapshot({
        revision: 1,
        windowFullscreen: true,
        localEnvironmentEnabled: false,
      })
    )

    expect(bridge.getWindowFullscreenState()).toBe(true)
    expect(bridge.getLocalEnvironmentEnabled()).toBe(false)
    expect(seen).toEqual([true])
  })

  it('keeps the newer snapshot when an older one arrives late', () => {
    const { bridge, emit } = makeBridge(
      makeSnapshot({ revision: 2, windowFullscreen: true })
    )
    emit(
      BRIDGE_EVENTS.snapshot,
      makeSnapshot({ revision: 1, windowFullscreen: false })
    )
    expect(bridge.getWindowFullscreenState()).toBe(true)
  })

  it('reports the local server state and its changes', () => {
    const { bridge, emit } = makeBridge(makeSnapshot())
    const states: unknown[] = []
    bridge.onLocalServerStateChange(state => states.push(state))
    const blocked = {
      state: 'blocked',
      outcome: {
        kind: 'migrationMismatch',
        found: 120,
        pinned: 119,
        electronRelease: 'v0.1.0',
      },
    } as const

    emit(
      BRIDGE_EVENTS.snapshot,
      makeSnapshot({ revision: 1, localServer: blocked })
    )

    expect(bridge.getLocalServerState()).toEqual(blocked)
    expect(states).toEqual([blocked])
  })

  it('reports the saved language and a credential store failure', () => {
    const { bridge, emit } = makeBridge(makeSnapshot({ language: 'de' }))
    const seen: boolean[] = []
    bridge.onCredentialStoreUnavailableChange(unavailable =>
      seen.push(unavailable)
    )
    expect(bridge.getSavedLanguage()).toBe('de')
    expect(bridge.getCredentialStoreUnavailable()).toBe(false)

    emit(
      BRIDGE_EVENTS.snapshot,
      makeSnapshot({
        revision: 1,
        language: 'de',
        credentialStoreUnavailable: true,
      })
    )
    emit(
      BRIDGE_EVENTS.snapshot,
      makeSnapshot({
        revision: 2,
        language: 'fr',
        credentialStoreUnavailable: true,
      })
    )

    expect(bridge.getCredentialStoreUnavailable()).toBe(true)
    expect(seen).toEqual([true])
  })

  it('resolves getSnapShotState to the unavailable state and lists no dictation locale', async () => {
    const { bridge } = makeBridge(makeSnapshot())
    await expect(bridge.getSnapShotState()).resolves.toMatchObject({
      mode: 'unavailable',
    })
    await expect(bridge.appleSpeech.supportedLocales()).resolves.toEqual([])
  })

  it("maps a dropped file to the path from Tauri's drag event", () => {
    const { bridge, emit } = makeBridge(makeSnapshot())
    emit(BRIDGE_EVENTS.dragEnter, { paths: ['/home/me/src/project'] })
    expect(bridge.getPathForFile(new File([], 'project'))).toBe(
      '/home/me/src/project'
    )
    expect(bridge.getPathForFile(new File([], 'other'))).toBe('')
  })

  it('delivers string menu actions only', () => {
    const { bridge, emit } = makeBridge(makeSnapshot())
    const actions: string[] = []
    bridge.onMenuAction(action => actions.push(action))
    emit(BRIDGE_EVENTS.menuAction, 'open-settings')
    emit(BRIDGE_EVENTS.menuAction, 42)
    expect(actions).toEqual(['open-settings'])
  })

  it('passes only the file name and binary content to the native clipboard', async () => {
    const calls: unknown[] = []
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return 'copied'
    })
    const { bridge } = makeBridge(makeSnapshot())
    await expect(
      bridge.copyFile?.({ name: '试.bin', data: Uint8Array.of(0, 255) })
    ).resolves.toBe('copied')
    expect(calls).toEqual([
      ['copy_file', { name: '试.bin', dataBase64: 'AP8=' }],
    ])
  })

  it('reads and saves the selected private network addresses', async () => {
    const calls: unknown[] = []
    const available = ['192.168.1.7', '100.64.1.2']
    const selected = ['100.64.1.2']
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return {
        available,
        selected: command === 'get_private_network_hosts' ? [] : selected,
      }
    })
    const { bridge } = makeBridge(makeSnapshot())
    await expect(bridge.getPrivateNetworkHosts?.()).resolves.toEqual({
      available,
      selected: [],
    })
    await expect(bridge.setPrivateNetworkHosts?.(selected)).resolves.toEqual({
      available,
      selected,
    })
    expect(calls).toEqual([
      ['get_private_network_hosts', {}],
      ['set_private_network_hosts', { hosts: selected }],
    ])
  })

  it('passes through a rejected private network selection', async () => {
    mockIPC(() => {
      throw 'Address no longer available.'
    })
    const { bridge } = makeBridge(makeSnapshot())
    await expect(
      bridge.setPrivateNetworkHosts?.(['192.168.1.7'])
    ).rejects.toThrow('Address no longer available.')
  })

  it('asks the shell for a pairing token only when the UI asks for one', async () => {
    const calls: unknown[] = []
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return {
        target: {
          alias: 'build',
          hostname: 'build',
          username: null,
          port: null,
        },
        httpBaseUrl: 'http://127.0.0.1:4100/',
        wsBaseUrl: 'ws://127.0.0.1:4100/',
        pairingToken: null,
        remotePort: 4100,
        remoteServerKind: 'managed',
      }
    })
    const { bridge } = makeBridge(makeSnapshot())
    const target = {
      alias: 'build',
      hostname: 'build',
      username: null,
      port: null,
    }

    await bridge.ensureSshEnvironment(target)
    await bridge.ensureSshEnvironment(target, {
      issuePairingToken: true,
      claimTunnel: true,
    })
    await bridge.releaseSshTunnelClaim('cancelled')
    await bridge.setConnectionCatalog('{}', 'saved')

    // A target saved without a host-key policy goes to the shell as `strict`.
    const sent = { ...target, hostKeyPolicy: 'strict' }
    expect(calls).toEqual([
      [
        'ensure_ssh_environment',
        { target: sent, issuePairingToken: false, claimTunnel: false },
      ],
      [
        'ensure_ssh_environment',
        { target: sent, issuePairingToken: true, claimTunnel: true },
      ],
      ['release_ssh_tunnel_claim', { claim: 'cancelled' }],
      ['set_connection_catalog', { catalog: '{}', sshTunnelClaim: 'saved' }],
    ])
  })

  it('sends a saved host-key policy to the shell unchanged', async () => {
    const calls: unknown[] = []
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return null
    })
    const { bridge } = makeBridge(makeSnapshot())
    const target = {
      alias: 'build',
      hostname: 'build',
      username: null,
      port: null,
      hostKeyPolicy: 'ask' as const,
    }

    await bridge.disconnectSshEnvironment(target)

    expect(calls).toEqual([['disconnect_ssh_environment', { target }]])
  })

  it('resolves a sign-in with the callback URL the shell received', async () => {
    const calls: unknown[] = []
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return command === 'receive_provider_auth_callback'
        ? 'http://127.0.0.1:1455/auth/callback?code=abc&state=s'
        : null
    })
    const { bridge } = makeBridge(makeSnapshot())
    const authorizationUrl =
      'https://auth.openai.com/api/accounts/authorize?state=s'

    await expect(
      bridge.receiveProviderAuthCallback(authorizationUrl)
    ).resolves.toBe('http://127.0.0.1:1455/auth/callback?code=abc&state=s')
    await expect(
      bridge.cancelProviderAuthCallback(authorizationUrl)
    ).resolves.toBeUndefined()
    expect(calls).toEqual([
      ['receive_provider_auth_callback', { authorizationUrl }],
      ['cancel_provider_auth_callback', { authorizationUrl }],
    ])
  })

  it('passes a null distro through, which follows the WSL default', async () => {
    const state = {
      enabled: true,
      distro: null,
      available: true,
      wslOnly: false,
      distros: [{ name: 'Ubuntu', isDefault: true, version: 2 }],
      preflightError: null,
    }
    const calls: unknown[] = []
    mockIPC((command, payload) => {
      calls.push([command, payload])
      return state
    })
    const { bridge } = makeBridge(makeSnapshot())

    await expect(bridge.setWslDistro(null)).resolves.toEqual(state)
    expect(calls).toEqual([['set_wsl_distro', { distro: null }]])
  })

  it("rejects with the shell's message when the user cancels the SSH password prompt", async () => {
    mockIPC(() => {
      throw 'SSH authentication cancelled for deploy@build.'
    })
    const { bridge } = makeBridge(makeSnapshot())
    await expect(
      bridge.ensureSshEnvironment({
        alias: 'build',
        hostname: 'build',
        username: 'deploy',
        port: null,
      })
    ).rejects.toThrow('SSH authentication cancelled for deploy@build.')
  })
})
