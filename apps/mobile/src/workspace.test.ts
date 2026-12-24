import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import type { Conversation, MobileClient } from "./types.ts";
import { createWorkspace } from "./workspace.ts";

function conversation(text: string): Conversation {
  return { messages: [{ id: text, text, role: "user" }], approvals: [] };
}
function mockClient(overrides: Partial<MobileClient>): MobileClient {
  return {
    listThreads: async () => ["a", "b"].map((id) => ({ id, title: id, project: "test" })),
    readThread: async (id) => conversation(id),
    send: async () => {},
    approve: async () => {},
    close: () => {},
    ...overrides,
  };
}

NodeTest.test("a slow response cannot replace a later selection", async (t) => {
  const slow = Promise.withResolvers<Conversation>();
  const store = createWorkspace(() =>
    mockClient({
      readThread: async (id) => (id === "a" ? slow.promise : conversation(id)),
    }),
  );
  t.after(store.pause);
  await store.resume();
  const earlier = store.select("a");
  await store.select("b");
  slow.resolve(conversation("a"));
  await earlier;
  NodeAssert.deepEqual(store.getSnapshot().conversation, conversation("b"));
});

NodeTest.test(
  "background closes the old socket without replaying an interrupted send",
  async (t) => {
    const response = Promise.withResolvers<void>();
    let sent = 0;
    let closed = 0;
    const store = createWorkspace(() =>
      mockClient({
        send: async () => {
          sent++;
          return response.promise;
        },
        close: () => {
          closed++;
        },
      }),
    );
    t.after(store.pause);
    await store.resume();
    await store.select("a");
    const result = store.send("hello");
    NodeAssert.equal(await store.send("duplicate"), false);
    store.pause();
    await store.resume();
    response.resolve();
    NodeAssert.equal(await result, false);
    NodeAssert.equal(sent, 1);
    NodeAssert.equal(closed, 1);
    NodeAssert.match(store.getSnapshot().error ?? "", /interrupted/);
    await store.refresh();
    NodeAssert.equal(store.getSnapshot().error, null);
  },
);

NodeTest.test("a rejected approval is not replayed or silently cleared on reload", async (t) => {
  const calls: unknown[] = [];
  const store = createWorkspace(() =>
    mockClient({
      approve: async (...args) => {
        calls.push(args);
        throw new Error("failure");
      },
    }),
  );
  t.after(store.pause);
  await store.resume();
  await store.select("b");
  NodeAssert.equal(await store.approve("request", false), false);
  NodeAssert.deepEqual(calls, [["b", "request", false]]);
  NodeAssert.match(store.getSnapshot().error ?? "", /not confirmed/);
});
