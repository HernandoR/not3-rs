/**
 * Electron Not3's web storage, which the shell read once from its Chromium profile, merged into
 * this webview's `localStorage` before any app script reads it. The merge rules are the fork's
 * (`apps/desktop/src/legacyLocalStorageMerge.ts`): a key this webview already holds wins, except
 * that the prompt stash and the composer drafts gain Electron's entries.
 */

interface MergeStorage {
  getItem(key: string): string | null
  setItem(key: string, value: string): void
}

const PROMPT_STASH_KEY = 't3code:prompt-stash:v2'
const COMPOSER_DRAFTS_KEY = 't3code:composer-drafts:v1'
/** Matches MAX_STASH_ENTRIES in apps/web/src/promptStashStore.ts. */
const MAX_STASH_ENTRIES = 20
const DRAFT_RECORD_FIELDS = [
  'draftsByThreadKey',
  'draftThreadsByThreadKey',
  'logicalProjectDraftThreadKeyByLogicalProjectKey',
] as const
/** Set in `sessionStorage` once merged: a reload runs the script again with the same items. */
const MERGED_FLAG = 'not3:legacy-local-storage-merged'

type JsonObject = Record<string, unknown>

const isObject = (value: unknown): value is JsonObject =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

function parseObject(raw: string): JsonObject | null {
  try {
    const parsed: unknown = JSON.parse(raw)
    return isObject(parsed) ? parsed : null
  } catch {
    return null
  }
}

function mergePromptStash(
  current: JsonObject,
  legacy: JsonObject
): JsonObject | null {
  const currentEntries = isObject(current.state) ? current.state.entries : null
  const legacyEntries = isObject(legacy.state) ? legacy.state.entries : null
  if (!Array.isArray(currentEntries) || !Array.isArray(legacyEntries))
    return null
  if (current.version !== legacy.version) return null
  const ids = new Set(
    currentEntries.map(entry => (isObject(entry) ? entry.id : undefined))
  )
  const added = legacyEntries.filter(
    entry => isObject(entry) && !ids.has(entry.id)
  )
  const state = isObject(current.state) ? current.state : {}
  return {
    ...current,
    state: {
      ...state,
      entries: [...currentEntries, ...added].slice(0, MAX_STASH_ENTRIES),
    },
  }
}

function mergeComposerDrafts(
  current: JsonObject,
  legacy: JsonObject
): JsonObject | null {
  if (current.version !== legacy.version) return null
  if (!isObject(current.state) || !isObject(legacy.state)) return null
  const state: JsonObject = { ...current.state }
  for (const field of DRAFT_RECORD_FIELDS) {
    const currentRecord = state[field]
    const legacyRecord = legacy.state[field]
    if (!isObject(currentRecord) || !isObject(legacyRecord)) return null
    state[field] = { ...legacyRecord, ...currentRecord }
  }
  return { ...current, state }
}

const MERGERS: Readonly<
  Record<string, (current: JsonObject, legacy: JsonObject) => JsonObject | null>
> = {
  [PROMPT_STASH_KEY]: mergePromptStash,
  [COMPOSER_DRAFTS_KEY]: mergeComposerDrafts,
}

const isMergedKey = (key: string) => Object.hasOwn(MERGERS, key)

function mergeValue(
  key: string,
  current: string,
  legacy: string
): string | null {
  const merge = isMergedKey(key) ? MERGERS[key] : undefined
  if (merge === undefined) return null
  const currentObject = parseObject(current)
  const legacyObject = parseObject(legacy)
  if (currentObject === null || legacyObject === null) return null
  const merged = merge(currentObject, legacyObject)
  return merged === null ? null : JSON.stringify(merged)
}

/** `false` when a value could not be stored, such as over the quota. */
function mergeLegacyLocalStorage(
  storage: MergeStorage,
  legacyItems: Readonly<Record<string, string>>
): boolean {
  let complete = true
  // Stash and drafts first, so a full quota costs layout state rather than prompts.
  const keys = Object.keys(legacyItems).sort(
    (left, right) => Number(isMergedKey(right)) - Number(isMergedKey(left))
  )
  for (const key of keys) {
    const legacy = legacyItems[key]
    if (legacy === undefined) continue
    const current = storage.getItem(key)
    const next = current === null ? legacy : mergeValue(key, current, legacy)
    if (next === null || next === current) continue
    try {
      storage.setItem(key, next)
    } catch {
      complete = false
    }
  }
  return complete
}

export interface LegacyImportTarget {
  readonly local: MergeStorage
  readonly session: MergeStorage
  /** Tells the shell the merge succeeded, so it records the import as done. */
  readonly complete: () => void
}

/** Merges once per webview session, and reports a merge that stored everything. */
export function importLegacyLocalStorage(
  items: Readonly<Record<string, string>>,
  { local, session, complete }: LegacyImportTarget
): void {
  if (session.getItem(MERGED_FLAG) !== null) return
  const merged = mergeLegacyLocalStorage(local, items)
  session.setItem(MERGED_FLAG, '1')
  if (merged) complete()
}
