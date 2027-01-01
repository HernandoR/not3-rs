import type { DesktopBridge, ScopedThreadRef } from '@t3tools/contracts'
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, expect, it } from 'vite-plus/test'

import { install } from './index.ts'
import { makeSnapshot } from './testing.ts'

afterEach(() => clearMocks())

it('boots a detached window only at its encoded thread route and returns it through native IPC', async () => {
  const thread = {
    environmentId: 'remote:1',
    threadId: 'task/12?#',
  } as ScopedThreadRef
  const snapshot = makeSnapshot({ threadWindows: [thread] })
  const calls: unknown[] = []
  mockIPC(
    (command, payload) => {
      if (command === 'get_bridge_snapshot') return snapshot
      calls.push([command, payload])
      return null
    },
    { shouldMockEvents: true }
  )
  install({
    snapshot,
    allowedOrigins: [window.location.origin],
    threadWindow: thread,
  })
  const { desktopBridge: bridge } = window as { desktopBridge?: DesktopBridge }
  expect(window.location.hash).toBe('#/remote%3A1/task%2F12%3F%23')
  expect(bridge?.getThreadWindow?.()).toEqual(thread)
  expect(bridge?.getOpenThreadWindows?.()).toEqual([thread])
  await bridge?.setTheme('dark')
  await bridge?.setNotificationBadge({ count: 1, image: null })
  await bridge?.revealWindow()
  expect(calls).toEqual([])
  await bridge?.showThreadWindow?.(thread, false)
  expect(calls).toContainEqual([
    'show_thread_window',
    { ...thread, detached: false },
  ])
})
