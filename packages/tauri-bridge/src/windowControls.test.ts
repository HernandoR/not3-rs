import { afterEach, expect, it } from 'vite-plus/test'

import {
  applyTitlebarVariables,
  CONTROLS_RIGHT_VAR,
  findMisalignedControls,
  TITLEBAR_HEIGHT_VAR,
  titlebarVariables,
} from './windowControls.ts'

afterEach(() => {
  document.body.innerHTML = ''
  document.documentElement.removeAttribute('style')
})

const measured = {
  windowControls: { centerY: 26, right: 70 },
  windowZoomFactor: 1,
}

it('centers the title bar row on the measured buttons', () => {
  expect(titlebarVariables(measured)).toEqual({
    [TITLEBAR_HEIGHT_VAR]: '52px',
    [CONTROLS_RIGHT_VAR]: '70px',
  })
})

it('converts window points to CSS pixels under page zoom', () => {
  expect(titlebarVariables({ ...measured, windowZoomFactor: 2 })).toEqual({
    [TITLEBAR_HEIGHT_VAR]: '26px',
    [CONTROLS_RIGHT_VAR]: '35px',
  })
})

it('removes the variables when no buttons sit over the page', () => {
  const root = document.documentElement
  applyTitlebarVariables(root, titlebarVariables(measured))
  expect(root.style.getPropertyValue(TITLEBAR_HEIGHT_VAR)).toBe('52px')

  applyTitlebarVariables(
    root,
    titlebarVariables({ windowControls: null, windowZoomFactor: 1 })
  )
  expect(root.style.getPropertyValue(TITLEBAR_HEIGHT_VAR)).toBe('')
  expect(root.style.getPropertyValue(CONTROLS_RIGHT_VAR)).toBe('')
})

function placeAt(element: Element, top: number, height: number): void {
  element.getBoundingClientRect = () => new DOMRect(0, top, 28, height)
}

it('reports only visible title bar controls whose center is off the buttons', () => {
  document.body.innerHTML = `
    <div data-window-titlebar>
      <button id="aligned"></button>
      <a id="low" href="/"></a>
      <button id="hidden"></button>
    </div>
    <button id="elsewhere"></button>`
  const byId = (id: string): Element => {
    const element = document.getElementById(id)
    if (!element) throw new Error(`missing #${id}`)
    return element
  }
  placeAt(byId('aligned'), 12, 28)
  placeAt(byId('low'), 15, 28)
  byId('hidden').getBoundingClientRect = () => new DOMRect()
  placeAt(byId('elsewhere'), 100, 28)

  const found = findMisalignedControls(document, measured)
  expect(found.map(({ element, offset }) => [element.id, offset])).toEqual([
    ['low', 3],
  ])
})
