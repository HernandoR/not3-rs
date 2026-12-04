import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

import { clearMocks, mockIPC } from '@tauri-apps/api/mocks'
import { afterEach, describe, expect, it } from 'vite-plus/test'

import { createDesktopBridge } from './bridge.ts'
import { SnapshotStore } from './snapshot.ts'
import { makeSnapshot } from './testing.ts'
import { BridgeMethodNotImplementedError } from './unavailable.ts'

const PARITY_DOC = join(
  dirname(fileURLToPath(import.meta.url)),
  '../../../docs/developer/bridge-parity.md'
)

type Method = (...args: unknown[]) => unknown

/** Every function on the bridge, by its dotted path (`preview.recording.save`). */
function methodPaths(value: object, prefix = ''): Map<string, Method> {
  const paths = new Map<string, Method>()
  for (const [key, member] of Object.entries(value)) {
    const path = `${prefix}${key}`
    if (typeof member === 'function') paths.set(path, member as Method)
    else if (typeof member === 'object' && member !== null) {
      for (const entry of methodPaths(member as object, `${path}.`)) {
        paths.set(...entry)
      }
    }
  }
  return paths
}

function documentedRows(): Map<string, string> {
  const rows = new Map<string, string>()
  for (const line of readFileSync(PARITY_DOC, 'utf8').split('\n')) {
    const match = /^\| `([\w.]+)` \| \w+ \| (.+) \|$/.exec(line)
    if (match?.[1] && match[2]) rows.set(match[1], match[2])
  }
  return rows
}

afterEach(() => clearMocks())

describe('docs/developer/bridge-parity.md', () => {
  const bridge = createDesktopBridge({
    snapshot: new SnapshotStore(makeSnapshot()),
    listen: () => () => undefined,
  })
  const methods = methodPaths(bridge)
  const rows = documentedRows()

  it('lists every bridge method once', () => {
    expect([...rows.keys()].sort()).toEqual([...methods.keys()].sort())
  })

  it('marks exactly the methods that reject as not implemented', async () => {
    mockIPC(() => null)
    const rejecting: string[] = []
    for (const [path, status] of rows) {
      if (
        !status.startsWith('Not implemented') &&
        !status.startsWith('Implemented: Rust command')
      ) {
        continue
      }
      // Called without arguments, a command method may throw before it returns a promise.
      const outcome = await (async () => methods.get(path)?.())().catch(
        (error: unknown) => error
      )
      if (outcome instanceof BridgeMethodNotImplementedError)
        rejecting.push(path)
    }
    const documented = [...rows]
      .filter(([, status]) => status.startsWith('Not implemented'))
      .map(([path]) => path)
    expect(rejecting.sort()).toEqual(documented.sort())
  })
})
