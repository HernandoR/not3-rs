import type { BridgeSnapshot } from './bindings.ts'

export type { BridgeSnapshot }

type SnapshotListener = (next: BridgeSnapshot, previous: BridgeSnapshot) => void

/**
 * The values the UI reads synchronously. The shell seeds it through the initialization script and
 * replaces it whole on every `snapshot-updated` event.
 */
export class SnapshotStore {
  #current: BridgeSnapshot
  readonly #listeners = new Set<SnapshotListener>()

  constructor(initial: BridgeSnapshot) {
    this.#current = initial
  }

  get current(): BridgeSnapshot {
    return this.#current
  }

  /** Ignores a snapshot older than the current one, such as a slow reply that an event overtook. */
  replace(next: BridgeSnapshot): void {
    const previous = this.#current
    if (next.revision < previous.revision) return
    this.#current = next
    for (const listener of this.#listeners) listener(next, previous)
  }

  subscribe(listener: SnapshotListener): () => void {
    this.#listeners.add(listener)
    return () => {
      this.#listeners.delete(listener)
    }
  }
}
