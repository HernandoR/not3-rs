type Unsubscribe = () => void;

/**
 * Queues one kind of desktop SSH prompt for the life of the page, so a prompt
 * that arrives while no dialog is mounted still waits for one.
 */
export function createSshPromptQueue<Request extends { readonly requestId: string }>() {
  let queue: readonly Request[] = [];
  const listeners = new Set<() => void>();

  const set = (next: readonly Request[]) => {
    queue = next;
    for (const listener of listeners) listener();
  };

  const remove = (requestId: string) => {
    if (!queue.some((request) => request.requestId === requestId)) return;
    set(queue.filter((request) => request.requestId !== requestId));
  };

  return {
    start: (
      onRequest: (listener: (request: Request) => void) => Unsubscribe,
      onSettled: (listener: (requestId: string) => void) => Unsubscribe,
    ): Unsubscribe => {
      const stopRequests = onRequest((request) => {
        if (queue.some((queued) => queued.requestId === request.requestId)) return;
        set([...queue, request]);
      });
      const stopSettled = onSettled(remove);
      return () => {
        stopRequests();
        stopSettled();
      };
    },
    remove,
    subscribe: (listener: () => void): Unsubscribe => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    read: () => queue,
  };
}
