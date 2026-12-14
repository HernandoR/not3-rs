import {
  type EnvironmentId,
  INCOGNITO_BROWSER_PROFILE_ID,
} from '@t3tools/contracts'
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, describe, expect, it } from 'vite-plus/test'

import { BRIDGE_EVENTS, createPreviewBridge, type Listen } from './bridge.ts'

const silent: Listen = () => () => undefined

function recordCalls(answer: (command: string) => unknown = () => null) {
  const calls: [string, unknown][] = []
  mockIPC((command, payload) => {
    calls.push([command, payload])
    return answer(command)
  })
  return calls
}

afterEach(() => clearMocks())

describe('createPreviewBridge', () => {
  it('creates a tab with its defaults, incognito for the incognito profile', async () => {
    const calls = recordCalls()
    const preview = createPreviewBridge(silent)

    await preview.createTab('tab-a', { zoomFactor: 1.25, colorScheme: 'dark' })
    await preview.createTab('tab-b', {
      profileId: INCOGNITO_BROWSER_PROFILE_ID,
    })

    expect(calls).toEqual([
      [
        'preview_create_tab',
        {
          tabId: 'tab-a',
          zoomFactor: 1.25,
          colorScheme: 'dark',
          incognito: false,
        },
      ],
      [
        'preview_create_tab',
        {
          tabId: 'tab-b',
          zoomFactor: null,
          colorScheme: null,
          incognito: true,
        },
      ],
    ])
  })

  it('places the webview over the rect the UI reports, and hides it on null', async () => {
    const calls = recordCalls()
    const preview = createPreviewBridge(silent)
    const bounds = { x: 1, y: 2, width: 300, height: 200 }

    await preview.setBounds('tab-a', bounds)
    await preview.setBounds('tab-a', null)

    expect(calls).toEqual([
      ['preview_set_bounds', { tabId: 'tab-a', bounds }],
      ['preview_set_bounds', { tabId: 'tab-a', bounds: null }],
    ])
  })

  it("resolves a pick with the shell's annotation, or null when cancelled", async () => {
    const picked = {
      submission: 'attach',
      annotation: { id: 'annotation-1', elements: [] },
    }
    let answer: unknown = picked
    const calls = recordCalls(command =>
      command === 'preview_pick_element' ? answer : null
    )
    const preview = createPreviewBridge(silent)

    await expect(preview.pickElement('tab-a')).resolves.toEqual(picked)
    answer = null
    await expect(preview.pickElement('tab-a')).resolves.toBeNull()
    await preview.cancelPickElement('tab-a')

    expect(calls.at(-1)).toEqual([
      'preview_tab_action',
      { tabId: 'tab-a', action: 'cancelPick' },
    ])
  })

  it('reports user screenshots and recordings as a capture the system webview cannot make', async () => {
    const preview = createPreviewBridge(silent)

    await expect(preview.captureScreenshot('tab-a')).resolves.toEqual({
      _tag: 'PreviewCaptureFailure',
      reason: 'capture-unavailable',
      stage: 'screenshot',
    })
    await expect(preview.recording.startScreencast('tab-a')).resolves.toEqual({
      _tag: 'PreviewCaptureFailure',
      reason: 'capture-unavailable',
      stage: 'recording-start',
    })
  })

  it('lists no browser to import cookies from', async () => {
    const preview = createPreviewBridge(silent)
    await expect(preview.listBrowserImportSources()).resolves.toEqual([])
  })

  it('delivers the state, link and find events the shell sends', () => {
    const handlers = new Map<string, (payload: unknown) => void>()
    const listen: Listen = (event, handler) => {
      handlers.set(event, handler as (payload: unknown) => void)
      return () => handlers.delete(event)
    }
    const preview = createPreviewBridge(listen)
    const states: string[] = []
    const links: unknown[] = []
    preview.onStateChange(tabId => states.push(tabId))
    preview.onOpenLink(event => links.push(event))

    handlers.get(BRIDGE_EVENTS.previewStateChange)?.({
      tabId: 'tab-a',
      state: { tabId: 'tab-a' },
    })
    const link = {
      tabId: 'tab-a',
      url: 'https://example.com/',
      background: false,
    }
    handlers.get(BRIDGE_EVENTS.previewOpenLink)?.(link)

    expect(states).toEqual(['tab-a'])
    expect(links).toEqual([link])
  })

  it('forwards, lists, stops, and checks loopback sharing through Tauri commands', async () => {
    const sshEnv = 'ssh:host' as EnvironmentId
    const forward = { environmentId: sshEnv, remotePort: 3000, localPort: 3001 }
    const calls = recordCalls(command => {
      switch (command) {
        case 'preview_shares_loopback':
          return false
        case 'preview_forward_port':
          return forward
        case 'preview_list_port_forwards':
          return [forward]
        default:
          return null
      }
    })
    const preview = createPreviewBridge(silent)

    await expect(preview.sharesLoopback(sshEnv)).resolves.toBe(false)
    await expect(preview.forwardPort(sshEnv, 3000)).resolves.toEqual(forward)
    await expect(preview.listPortForwards()).resolves.toEqual([forward])
    await preview.stopPortForward(sshEnv, 3000)

    expect(calls).toEqual([
      ['preview_shares_loopback', { environmentId: 'ssh:host' }],
      ['preview_forward_port', { environmentId: 'ssh:host', remotePort: 3000 }],
      ['preview_list_port_forwards', {}],
      [
        'preview_stop_port_forward',
        { environmentId: 'ssh:host', remotePort: 3000 },
      ],
    ])
  })

  it('surfaces Rust error tags from sharesLoopback and forwardPort', async () => {
    mockIPC(command => {
      if (command === 'preview_shares_loopback') {
        return Promise.reject(
          'LoopbackTunnelUnavailableError: Connect to this SSH environment before forwarding a port.'
        )
      }
      if (command === 'preview_forward_port') {
        return Promise.reject(
          'LoopbackTunnelSameMachineError: This environment already shares loopback with this machine.'
        )
      }
      return null
    })
    const preview = createPreviewBridge(silent)

    await expect(
      preview.sharesLoopback('ssh:offline' as EnvironmentId)
    ).rejects.toThrow('LoopbackTunnelUnavailableError')
    await expect(
      preview.forwardPort('local' as EnvironmentId, 3000)
    ).rejects.toThrow('LoopbackTunnelSameMachineError')
  })

  it('delivers array port forward events and ignores non-array payloads', () => {
    const handlers = new Map<string, (payload: unknown) => void>()
    const listen: Listen = (event, handler) => {
      handlers.set(event, handler as (payload: unknown) => void)
      return () => handlers.delete(event)
    }
    const preview = createPreviewBridge(listen)
    const delivered: unknown[] = []
    preview.onPortForwards(forwards => delivered.push(forwards))

    const snapshot = [
      { environmentId: 'ssh:host', remotePort: 5173, localPort: 5173 },
    ]
    handlers.get(BRIDGE_EVENTS.previewPortForwards)?.({ invalid: true })
    handlers.get(BRIDGE_EVENTS.previewPortForwards)?.(snapshot)

    expect(delivered).toEqual([snapshot])
  })

  it('wires revealArtifact, copyArtifactToClipboard, and readArtifact through commands', async () => {
    const encoded = btoa(String.fromCharCode(0x89, 0x50, 0x4e, 0x47))
    const calls = recordCalls(command =>
      command === 'preview_read_artifact' ? encoded : null
    )
    const preview = createPreviewBridge(silent)

    await preview.revealArtifact('/tmp/preview-artifacts/shot.png')
    await preview.copyArtifactToClipboard('/tmp/preview-artifacts/shot.png')
    const bytes = await preview.readArtifact('shot', 1024)

    expect(Array.from(bytes)).toEqual([0x89, 0x50, 0x4e, 0x47])
    expect(calls).toEqual([
      ['preview_reveal_artifact', { path: '/tmp/preview-artifacts/shot.png' }],
      [
        'preview_copy_artifact_to_clipboard',
        { path: '/tmp/preview-artifacts/shot.png' },
      ],
      ['preview_read_artifact', { artifactId: 'shot', maxBytes: 1024 }],
    ])
  })

  it('encodes recording bytes as base64 in recording.save', async () => {
    const artifact = {
      id: 'browser-recording-123',
      tabId: 'tab-a',
      path: '/tmp/preview-artifacts/browser-recording-123.webm',
      mimeType: 'video/webm',
      sizeBytes: 4,
      createdAt: '2026-01-01T00:00:00.000Z',
    }
    const calls = recordCalls(() => artifact)
    const preview = createPreviewBridge(silent)
    const payload = new Uint8Array([1, 2, 3, 255])

    const saved = await preview.recording.save('tab-a', 'video/webm', payload)

    expect(saved).toEqual(artifact)
    expect(calls).toEqual([
      [
        'preview_recording_save',
        {
          tabId: 'tab-a',
          mimeType: 'video/webm',
          dataBase64: btoa(String.fromCharCode(1, 2, 3, 255)),
        },
      ],
    ])
  })

  it('forwards pictureInPicture.open and close commands and pointer events', async () => {
    const calls = recordCalls()
    const handlers = new Map<string, (payload: unknown) => void>()
    const listen: Listen = (event, handler) => {
      handlers.set(event, handler as (payload: unknown) => void)
      return () => handlers.delete(event)
    }
    const preview = createPreviewBridge(listen)

    await preview.pictureInPicture.open('tab-a')
    await preview.pictureInPicture.close('tab-a')
    expect(calls).toEqual([
      ['preview_picture_in_picture_open', { tabId: 'tab-a' }],
      ['preview_picture_in_picture_close', { tabId: 'tab-a' }],
    ])

    const pointerEvents: unknown[] = []
    preview.onPointerEvent(event => pointerEvents.push(event))
    const event = {
      tabId: 'tab-a',
      phase: 'click' as const,
      x: 120,
      y: 240,
      sequence: 1,
      createdAt: '2026-01-01T00:00:00.000Z',
    }
    handlers.get(BRIDGE_EVENTS.previewPointerEvent)?.('ignored')
    handlers.get(BRIDGE_EVENTS.previewPointerEvent)?.(event)

    expect(pointerEvents).toEqual([event])
  })
})
