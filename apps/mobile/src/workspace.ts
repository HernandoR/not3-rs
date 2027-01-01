import type { Conversation, MobileClient, Thread } from "./types.ts";

interface Snapshot {
  threads: Thread[];
  drafts: Map<string, string>;
  selectedId: string | null;
  conversation: Conversation | null;
  loading: boolean;
  busy: boolean;
  error: string | null;
}

// One connection per foreground session. A late response must never populate
// another thread or a new session, even if both have the same thread ID.
export function createWorkspace(open: () => MobileClient, onConnection?: (ready: boolean) => void) {
  let state: Snapshot = {
    threads: [],
    drafts: new Map(),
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
  const errors = new Map<string, string>();
  const answered = new Map<string, Set<string>>();
  let writing: string | null = null;

  function update(changes: Partial<Snapshot>) {
    state = { ...state, ...changes };
    for (const notify of listeners) notify();
  }

  async function refresh() {
    clearTimeout(timer);
    if (!client || writing !== null) return;
    const current = ++generation;
    const mutationError = errors.get(state.selectedId ?? "") ?? null;
    const { selectedId } = state;
    if (!state.threads.length || (selectedId && !state.conversation)) update({ loading: true });
    try {
      const [threads, projection] = await Promise.all([
        client.listThreads(),
        selectedId ? client.readThread(selectedId) : null,
      ]);
      if (current !== generation) return;
      onConnection?.(true);
      failureCount = 0;
      let conversation = projection;
      const hidden = selectedId && answered.get(selectedId);
      if (conversation && hidden) {
        conversation = {
          ...conversation,
          approvals: conversation.approvals.filter(({ id }) => !hidden.has(id)),
        };
      }
      update({ threads, conversation, loading: false, busy: false, error: mutationError });
    } catch {
      if (current !== generation) return;
      onConnection?.(false);
      failureCount++;
      update({
        loading: false,
        busy: false,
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

  async function submit(
    id: string,
    action: { text: string } | { request: string; allow: boolean },
  ) {
    if (!client || state.selectedId !== id || state.busy || !state.conversation || state.error)
      return false;
    const target = client;
    generation++;
    clearTimeout(timer);
    writing = id;
    update({ busy: true, loading: false });
    try {
      if ("text" in action) await target.send(id, action.text);
      else await target.approve(id, action.request, action.allow);
    } catch {
      if (client !== target) return false;
      writing = null;
      errors.set(id, "Action not confirmed. Check the thread before trying again.");
      await refresh();
      return false;
    }
    if (client !== target) return false;
    writing = null;
    // Commit the acknowledgement to its original thread before unlocking.
    // A stale projection must not make an answered request actionable again.
    if ("text" in action) {
      if (state.drafts.get(id) === action.text) {
        const drafts = new Map(state.drafts);
        drafts.delete(id);
        update({ drafts });
      }
    } else {
      const hidden = answered.get(id) ?? new Set<string>();
      hidden.add(action.request);
      answered.set(id, hidden);
      if (state.selectedId === id && state.conversation) {
        const { messages, approvals } = state.conversation;
        update({
          conversation: { messages, approvals: approvals.filter((a) => a.id !== action.request) },
        });
      }
    }
    await refresh();
    return true;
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
      if (writing) errors.set(writing, "Action interrupted. Check the thread before trying again.");
      writing = null;
      update({ busy: false, loading: false, error: errors.get(state.selectedId ?? "") ?? null });
    },
    select(id: string | null) {
      if (id === state.selectedId) return;
      update({ selectedId: id, conversation: null, error: errors.get(id ?? "") ?? null });
      return refresh();
    },
    refresh() {
      if (state.loading || state.busy) return;
      if (state.selectedId) errors.delete(state.selectedId);
      return refresh();
    },
    setDraft(id: string, text: string) {
      update({ drafts: new Map(state.drafts).set(id, text) });
    },
    async send(id: string) {
      const text = state.drafts.get(id);
      return text?.trim() ? submit(id, { text }) : false;
    },
    async approve(id: string, request: string, allow: boolean) {
      if (!state.conversation?.approvals.some((a) => a.id === request)) return false;
      return submit(id, { request, allow });
    },
  };
}
