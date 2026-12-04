import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, expect, it, vi } from 'vite-plus/test'

import { install } from './index.ts'
import { makeSnapshot } from './testing.ts'

afterEach(() => clearMocks())

function middleClickIsBlocked(): boolean {
  const event = new MouseEvent('mouseup', { button: 1, cancelable: true })
  window.dispatchEvent(event)
  return event.defaultPrevented
}

it('blocks middle-click paste once the shell reports primary paste is off', async () => {
  mockIPC(() => makeSnapshot({ revision: 1, primaryPasteEnabled: false }), {
    shouldMockEvents: true,
  })

  install({
    snapshot: makeSnapshot({ primaryPasteEnabled: true }),
    allowedOrigins: [window.location.origin],
  })
  expect(middleClickIsBlocked()).toBe(false)

  await vi.waitFor(() => expect(middleClickIsBlocked()).toBe(true))
})
