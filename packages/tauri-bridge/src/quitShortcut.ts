import type { QuitKey } from './bindings.ts'

/** Outside macOS the main webview owns Ctrl+Q, not the native menu. */
export function installQuitShortcut(send: (key: QuitKey) => void): () => void {
  let pending = false
  function keydown(event: KeyboardEvent) {
    if (
      event.ctrlKey &&
      !event.altKey &&
      !event.shiftKey &&
      !event.metaKey &&
      event.key.toLowerCase() === 'q'
    ) {
      event.preventDefault()
      event.stopImmediatePropagation()
      pending = true
      send(event.repeat ? 'repeat' : 'press')
    } else if (pending && event.key !== 'Control') {
      cancel()
    }
  }
  function keyup(event: KeyboardEvent) {
    if (pending && (event.key.toLowerCase() === 'q' || event.key === 'Control'))
      send('release')
  }
  function cancel() {
    if (pending) send('cancel')
    pending = false
  }
  window.addEventListener('keydown', keydown, true)
  window.addEventListener('keyup', keyup, true)
  window.addEventListener('blur', cancel)
  return () => {
    window.removeEventListener('keydown', keydown, true)
    window.removeEventListener('keyup', keyup, true)
    window.removeEventListener('blur', cancel)
  }
}
