import { INCOGNITO_BROWSER_PROFILE_ID } from '@t3tools/contracts'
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
})
