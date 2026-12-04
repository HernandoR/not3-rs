import type { DesktopBridge } from '@t3tools/contracts'
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, expect, it } from 'vite-plus/test'

import { install } from './index.ts'
import { makeSnapshot } from './testing.ts'

afterEach(() => clearMocks())

it("leaves desktopBridge undefined on a page outside the app's origins", () => {
  mockIPC(() => makeSnapshot(), { shouldMockEvents: true })
  expect(window.location.origin).not.toBe('tauri://localhost')

  install({ snapshot: makeSnapshot(), allowedOrigins: ['tauri://localhost'] })

  expect('desktopBridge' in window).toBe(false)
})

it('installs the bridge on an app origin with the boot snapshot', () => {
  mockIPC(() => makeSnapshot(), { shouldMockEvents: true })

  install({
    snapshot: makeSnapshot({ clientPlatform: 'darwin' }),
    allowedOrigins: [window.location.origin],
  })

  const { desktopBridge } = window as { desktopBridge?: DesktopBridge }
  expect(desktopBridge?.getClientPlatform()).toBe('darwin')
})
