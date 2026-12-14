// Runs in every preview page before its own scripts. The shell calls these functions with
// `eval`; picking posts its one message to the shell's not3-preview scheme.
;(() => {
  if (window.top !== window) return
  const PICK_URL = __PICK_URL__
  const STYLE_PROPERTIES = [
    'display',
    'position',
    'width',
    'height',
    'margin',
    'padding',
    'color',
    'background-color',
    'font-family',
    'font-size',
    'font-weight',
    'line-height',
    'border',
    'border-radius',
  ]

  const post = message => {
    fetch(PICK_URL, {
      method: 'POST',
      mode: 'no-cors',
      body: JSON.stringify(message),
    }).catch(() => {})
  }

  let lastPointerMoveAt = 0
  addEventListener(
    'mousemove',
    event => {
      if (!Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) return
      const now = Date.now()
      if (now - lastPointerMoveAt < 50) return
      lastPointerMoveAt = now
      post({
        type: 'pointer',
        phase: 'move',
        x: event.clientX,
        y: event.clientY,
      })
    },
    { capture: true, passive: true }
  )
  addEventListener(
    'click',
    event => {
      if (!Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) return
      post({
        type: 'pointer',
        phase: 'click',
        x: event.clientX,
        y: event.clientY,
      })
    },
    { capture: true, passive: true }
  )

  const selectorOf = element => {
    const parts = []
    for (let node = element; node && node.nodeType === 1 && parts.length < 6; ) {
      if (node.id) {
        parts.unshift(`#${CSS.escape(node.id)}`)
        break
      }
      const tag = node.tagName.toLowerCase()
      const parent = node.parentElement
      if (!parent) {
        parts.unshift(tag)
        break
      }
      const siblings = Array.from(parent.children).filter(
        child => child.tagName === node.tagName
      )
      parts.unshift(
        siblings.length > 1
          ? `${tag}:nth-of-type(${siblings.indexOf(node) + 1})`
          : tag
      )
      node = parent
    }
    return parts.length > 0 ? parts.join(' > ') : null
  }

  // React keeps its fiber on the element; the nearest named function component names it.
  const componentOf = element => {
    const key = Object.keys(element).find(name =>
      name.startsWith('__reactFiber$')
    )
    for (let fiber = key ? element[key] : null; fiber; fiber = fiber.return) {
      const type = fiber.type
      if (typeof type === 'function') {
        const name = type.displayName || type.name
        if (name) return String(name).slice(0, 256)
      }
    }
    return null
  }

  const describe = element => {
    const style = getComputedStyle(element)
    const rect = element.getBoundingClientRect()
    return {
      element: {
        tagName: element.tagName.toLowerCase().slice(0, 64),
        selector: selectorOf(element)?.slice(0, 2048) ?? null,
        htmlPreview: element.outerHTML.slice(0, 4096),
        componentName: componentOf(element),
        styles: STYLE_PROPERTIES.map(
          name => `${name}: ${style.getPropertyValue(name)};`
        ).join('\n'),
      },
      rect: { x: rect.x, y: rect.y, width: rect.width, height: rect.height },
    }
  }

  let picking = null

  const stopPicking = () => {
    if (!picking) return
    picking.dispose()
    picking = null
  }

  const pick = () => {
    stopPicking()
    const box = document.createElement('div')
    box.style.cssText =
      'position:fixed;z-index:2147483647;pointer-events:none;box-sizing:border-box;' +
      'border:2px solid #3b82f6;background:rgba(59,130,246,.15);border-radius:2px;display:none'
    document.documentElement.appendChild(box)
    let target = null
    const targetAt = event => {
      const element = document.elementFromPoint(event.clientX, event.clientY)
      return element && element !== box ? element : null
    }
    const move = event => {
      target = targetAt(event)
      if (!target) {
        box.style.display = 'none'
        return
      }
      const rect = target.getBoundingClientRect()
      Object.assign(box.style, {
        display: 'block',
        left: `${rect.left}px`,
        top: `${rect.top}px`,
        width: `${rect.width}px`,
        height: `${rect.height}px`,
      })
    }
    const swallow = event => {
      event.preventDefault()
      event.stopImmediatePropagation()
    }
    const click = event => {
      swallow(event)
      const element = targetAt(event) ?? target
      stopPicking()
      if (element) post({ type: 'picked', ...describe(element) })
      else post({ type: 'cancelled' })
    }
    const key = event => {
      if (event.key !== 'Escape') return
      swallow(event)
      stopPicking()
      post({ type: 'cancelled' })
    }
    const options = { capture: true }
    const pressed = ['pointerdown', 'mousedown', 'pointerup', 'mouseup']
    addEventListener('mousemove', move, options)
    addEventListener('click', click, options)
    addEventListener('keydown', key, options)
    for (const name of pressed) addEventListener(name, swallow, options)
    picking = {
      dispose: () => {
        removeEventListener('mousemove', move, options)
        removeEventListener('click', click, options)
        removeEventListener('keydown', key, options)
        for (const name of pressed) removeEventListener(name, swallow, options)
        box.remove()
      },
    }
  }

  let muted = false
  const applyMuted = root => {
    for (const media of root.querySelectorAll?.('audio, video') ?? []) {
      media.muted = muted
    }
  }
  new MutationObserver(() => {
    if (muted) applyMuted(document)
  }).observe(document, { childList: true, subtree: true })

  const countMatches = text => {
    const haystack = (document.body?.innerText ?? '').toLocaleLowerCase()
    const needle = text.toLocaleLowerCase()
    let count = 0
    for (
      let index = haystack.indexOf(needle);
      index !== -1;
      index = haystack.indexOf(needle, index + needle.length)
    ) {
      count += 1
    }
    return count
  }

  Object.defineProperty(window, __PAGE_API__, {
    value: Object.freeze({
      pick,
      cancelPick: stopPicking,
      setMuted: value => {
        muted = value === true
        applyMuted(document)
      },
      find: (text, forward) => {
        window.find(text, false, !forward, true, false, false, false)
        return countMatches(text)
      },
    }),
  })
})()
