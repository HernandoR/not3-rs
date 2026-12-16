import { expect, it } from 'vite-plus/test'

import { installQuitShortcut } from './quitShortcut.ts'

it('captures Ctrl+Q, distinguishes repeats and cancels on other input or blur', () => {
  const keys: string[] = []
  const stop = installQuitShortcut(key => keys.push(key))
  function press(init: KeyboardEventInit = {}) {
    return window.dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'q',
        ctrlKey: true,
        cancelable: true,
        ...init,
      })
    )
  }
  try {
    expect(press({ shiftKey: true })).toBe(true)
    expect(press({ ctrlKey: false })).toBe(true)
    expect(press({ altKey: true })).toBe(true)
    expect(press()).toBe(false)
    expect(press({ repeat: true })).toBe(false)
    window.dispatchEvent(new KeyboardEvent('keyup', { key: 'Control' }))
    expect(press({ key: 'x' })).toBe(true)
    press()
    window.dispatchEvent(new Event('blur'))
  } finally {
    stop()
  }
  expect(press()).toBe(true)
  expect(keys).toEqual([
    'press',
    'repeat',
    'release',
    'cancel',
    'press',
    'cancel',
  ])
})
