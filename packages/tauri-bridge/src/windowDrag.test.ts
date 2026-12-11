import { afterEach, expect, it, vi } from 'vite-plus/test'

import { installWindowDrag, startsWindowDrag } from './windowDrag.ts'

afterEach(() => {
  document.body.innerHTML = ''
})

function render(html: string): void {
  document.body.innerHTML = html
}

function byId(id: string): Element {
  const element = document.getElementById(id)
  if (!element) throw new Error(`missing #${id}`)
  return element
}

it('drags from a drag region and its plain descendants', () => {
  render(
    '<header class="drag-region" id="bar"><span id="title">Title</span></header>'
  )
  expect(startsWindowDrag(byId('bar'))).toBe(true)
  expect(startsWindowDrag(byId('title'))).toBe(true)
})

it('does not drag from controls inside a drag region', () => {
  render(`
    <header class="drag-region">
      <button><svg id="icon"></svg></button>
      <a id="link" href="/">Home</a>
      <div class="flex [-webkit-app-region:no-drag]"><span id="opted-out"></span></div>
    </header>`)
  expect(startsWindowDrag(byId('icon'))).toBe(false)
  expect(startsWindowDrag(byId('link'))).toBe(false)
  expect(startsWindowDrag(byId('opted-out'))).toBe(false)
})

it('does not drag from the gaps of a clipped no-drag strip', () => {
  render(`
    <header class="drag-region">
      <div data-drag-region-clipped-no-drag id="strip"><span id="gap"></span></div>
    </header>`)
  expect(startsWindowDrag(byId('strip'))).toBe(false)
  expect(startsWindowDrag(byId('gap'))).toBe(false)
})

it('drags from an element that opts in with the Tailwind utility', () => {
  render('<div class="h-8 [-webkit-app-region:drag]"><i id="inner"></i></div>')
  expect(startsWindowDrag(byId('inner'))).toBe(true)
})

it('does not drag outside any drag region', () => {
  render('<main><p id="text">Body</p></main>')
  expect(startsWindowDrag(byId('text'))).toBe(false)
})

it('starts a drag on press and zooms on double-click', () => {
  render('<header class="drag-region" id="bar"></header>')
  const actions = {
    startDragging: vi.fn(() => Promise.resolve()),
    toggleMaximize: vi.fn(() => Promise.resolve()),
  }
  installWindowDrag(actions)

  const bar = byId('bar')
  bar.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, detail: 1 }))
  bar.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, detail: 2 }))
  bar.dispatchEvent(
    new MouseEvent('mousedown', { bubbles: true, button: 2, detail: 1 })
  )

  expect(actions.startDragging).toHaveBeenCalledTimes(1)
  expect(actions.toggleMaximize).toHaveBeenCalledTimes(1)
})
