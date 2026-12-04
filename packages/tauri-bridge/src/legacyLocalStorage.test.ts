import { describe, expect, it } from 'vite-plus/test'

import { importLegacyLocalStorage } from './legacyLocalStorage.ts'

const DRAFTS_KEY = 't3code:composer-drafts:v1'
const STASH_KEY = 't3code:prompt-stash:v2'

function memoryStorage(initial: Record<string, string> = {}) {
  const items = new Map(Object.entries(initial))
  return {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => void items.set(key, value),
    removeItem: (key: string) => void items.delete(key),
  }
}

const drafts = (byThread: Record<string, string>) =>
  JSON.stringify({
    version: 9,
    state: {
      draftsByThreadKey: Object.fromEntries(
        Object.entries(byThread).map(([thread, prompt]) => [thread, { prompt }])
      ),
      draftThreadsByThreadKey: {},
      logicalProjectDraftThreadKeyByLogicalProjectKey: {},
    },
  })

const stash = (...ids: string[]) =>
  JSON.stringify({ version: 2, state: { entries: ids.map(id => ({ id })) } })

const legacy = {
  [DRAFTS_KEY]: drafts({
    'env:shared': 'electron text',
    'env:old': 'only in Electron',
  }),
  [STASH_KEY]: stash('shared', 'old'),
  't3code:sidebar-width': '312',
}

describe('importLegacyLocalStorage', () => {
  it("merges Electron's web storage under the fork's rules and reports it once", () => {
    const local = memoryStorage({
      [DRAFTS_KEY]: drafts({ 'env:shared': 'tauri text' }),
      [STASH_KEY]: stash('new', 'shared'),
    })
    let completions = 0

    importLegacyLocalStorage(legacy, {
      local,
      session: memoryStorage(),
      complete: () => completions++,
    })

    const merged = JSON.parse(local.getItem(DRAFTS_KEY) ?? 'null')
    expect(merged.state.draftsByThreadKey).toEqual({
      'env:shared': { prompt: 'tauri text' },
      'env:old': { prompt: 'only in Electron' },
    })
    const ids = JSON.parse(
      local.getItem(STASH_KEY) ?? 'null'
    ).state.entries.map((entry: { id: string }) => entry.id)
    expect(ids).toEqual(['new', 'shared', 'old'])
    expect(local.getItem('t3code:sidebar-width')).toBe('312')
    expect(completions).toBe(1)
  })

  it('does not merge again when the page reloads in the same session', () => {
    const local = memoryStorage()
    const session = memoryStorage()
    let completions = 0
    const complete = () => completions++
    importLegacyLocalStorage(legacy, { local, session, complete })
    local.removeItem(DRAFTS_KEY)

    importLegacyLocalStorage(legacy, { local, session, complete })

    expect(local.getItem(DRAFTS_KEY)).toBeNull()
    expect(completions).toBe(1)
  })
})
