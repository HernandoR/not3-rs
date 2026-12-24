import type { Conversation, MobileClient, Thread } from "./types.ts";

interface Snapshot {
  threads: Thread[];
  selectedId: string | null;
  conversation: Conversation | null;
  loading: boolean;
  busy: boolean;
  error: string | null;
}

// One connection per foreground session. A late response must never populate
// another thread or a new session, even if both have the same thread ID.
export function createWorkspace(open: () => MobileClient) {
  let state: Snapshot = {
    threads: [],
    selectedId: null,
    conversation: null,
    loading: false,
    busy: false,
    error: null,
  };
  const listeners = new Set<() => void>();
  let client: MobileClient | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  let failureCount = 0;
  let mutationError: string | null = null;

  function update(changes: Partial<Snapshot>) {
    state = { ...state, ...changes };
    for (const notify of listeners) notify();
  }

  async function refresh() {
    clearTimeout(timer);
    if (!client || state.busy) return;
    const current = ++generation;
    const { selectedId } = state;
    if (!state.threads.length || (selectedId && !state.conversation)) update({ loading: true });
    try {
      const [threads, conversation] = await Promise.all([
        client.listThreads(),
        selectedId ? client.readThread(selectedId) : null,
      ]);
      if (current !== generation) return;
      failureCount = 0;
      update({ threads, conversation, loading: false, error: mutationError });
    } catch {
      if (current !== generation) return;
      failureCount++;
      update({
        loading: false,
        error: mutationError ?? "Cannot refresh. Check the computer and network, or pair again.",
      });
    } finally {
      if (current === generation) {
        timer = setTimeout(
          refresh,
          Math.min(30000, (selectedId ? 3000 : 8000) * 2 ** failureCount),
        );
      }
    }
  }

  async function submit(action: (rpc: MobileClient, id: string) => Promise<void>) {
    const { selectedId } = state;
    if (!client || !selectedId || state.busy || !state.conversation) return false;
    const target = client;
    generation++;
    clearTimeout(timer);
    mutationError = null;
    update({ busy: true, error: null, loading: false });
    try {
      await action(target, selectedId);
      return client === target && state.selectedId === selectedId;
    } catch {
      if (client === target)
        mutationError = "Action not confirmed. Check the thread before trying again.";
      return false;
    } finally {
      if (client === target) {
        update({ busy: false, error: mutationError });
        await refresh();
      }
    }
  }

  return {
    getSnapshot: () => state,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    resume() {
      if (client) return;
      client = open();
      failureCount = 0;
      return refresh();
    },
    pause() {
      generation++;
      clearTimeout(timer);
      const previous = client;
      client = null;
      previous?.close();
      if (state.busy) mutationError = "Action interrupted. Check the thread before trying again.";
      update({ busy: false, loading: false, error: mutationError });
    },
    select(id: string | null) {
      if (id === state.selectedId) return;
      mutationError = null;
      update({ selectedId: id, conversation: null, error: null });
      return refresh();
    },
    refresh() {
      if (state.loading || state.busy) return;
      mutationError = null;
      return refresh();
    },
    send: (text: string) => submit((rpc, id) => rpc.send(id, text)),
    approve: (request: string, allow: boolean) =>
      submit((rpc, id) => rpc.approve(id, request, allow)),
  };
}
