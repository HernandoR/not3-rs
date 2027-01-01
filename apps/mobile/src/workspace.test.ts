import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { createFeedbackLog } from "./feedback.ts";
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

NodeTest.test(
  "feedback ignores stale refreshes and records only connection state changes",
  async (t) => {
    const log = createFeedbackLog();
    const slow = Promise.withResolvers<[]>();
    let attempt = 0;
    const store = createWorkspace(
      () =>
        mockClient({
          listThreads: async () => {
            attempt++;
            if (attempt === 1) return slow.promise;
            if (attempt < 4) throw new Error("http://192.168.0.2:3773/pair#token=secret");
            return [];
          },
        }),
      log.connection,
    );
    t.after(store.pause);
    const stale = store.resume();
    store.pause();
    slow.resolve([]);
    await stale;
    NodeAssert.deepEqual(log.snapshot(), []);
    await store.resume();
    await store.refresh();
    await store.refresh();
    await store.refresh();
    NodeAssert.deepEqual(
      log.snapshot().map((line) => line.slice(10)),
      ["ERROR connection", "INFO connection ready"],
    );
  },
);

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
    store.setDraft("a", "hello");
    const result = store.send("a");
    NodeAssert.equal(await store.send("a"), false);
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
      readThread: async () => pending(),
      approve: async (...args) => {
        calls.push(args);
        throw new Error("failure");
      },
    }),
  );
  t.after(store.pause);
  await store.resume();
  await store.select("b");
  NodeAssert.equal(await store.approve("b", "request", false), false);
  NodeAssert.deepEqual(calls, [["b", "request", false]]);
  NodeAssert.match(store.getSnapshot().error ?? "", /not confirmed/);
});

function pending(): Conversation {
  return { messages: [], approvals: [{ id: "request", title: "Command", detail: "git status" }] };
}

NodeTest.test(
  "confirmed actions stay locked during refresh and stale reads cannot restore approvals",
  async (t) => {
    for (const approval of [false, true]) {
      const read = Promise.withResolvers<Conversation>();
      const started = Promise.withResolvers<void>();
      let calls = 0;
      const act = async () => {
        calls++;
      };
      const store = createWorkspace(() =>
        mockClient({
          send: act,
          approve: act,
          readThread: async () => {
            if (!calls) return pending();
            started.resolve();
            return read.promise;
          },
        }),
      );
      t.after(store.pause);
      await store.resume();
      await store.select("a");
      store.setDraft("a", "hello");
      const submit = () => (approval ? store.approve("a", "request", true) : store.send("a"));
      const first = submit();
      await started.promise;
      NodeAssert.equal(store.getSnapshot().busy, true);
      if (approval) NodeAssert.deepEqual(store.getSnapshot().conversation?.approvals, []);
      else NodeAssert.equal(store.getSnapshot().drafts.has("a"), false);
      NodeAssert.equal(await submit(), false);
      read.resolve(pending());
      NodeAssert.equal(await first, true);
      NodeAssert.equal(await submit(), false);
      NodeAssert.equal(calls, 1);
      NodeAssert.equal(store.getSnapshot().busy, false);
    }
  },
);

for (const outcome of ["success", "edited", "failure", "interrupted"]) {
  NodeTest.test(
    "send stays attached to its original thread after switching: " + outcome,
    async (t) => {
      const response = Promise.withResolvers<void>();
      const store = createWorkspace(() => mockClient({ send: () => response.promise }));
      t.after(store.pause);
      await store.resume();
      await store.select("a");
      store.setDraft("a", "first");
      const result = store.send("a");
      if (outcome === "edited") store.setDraft("a", "newer");
      await store.select("b");
      store.setDraft("b", "second");
      if (outcome === "interrupted") {
        store.pause();
        await store.resume();
      }
      if (outcome === "failure") response.reject(new Error("offline"));
      else response.resolve();
      const confirmed = outcome === "success" || outcome === "edited";
      NodeAssert.equal(await result, confirmed);
      NodeAssert.equal(store.getSnapshot().error, null);
      NodeAssert.deepEqual(store.getSnapshot().conversation, conversation("b"));
      NodeAssert.equal(store.getSnapshot().drafts.get("b"), "second");
      NodeAssert.equal(await store.send("a"), false);
      await store.select("a");
      NodeAssert.equal(
        store.getSnapshot().drafts.get("a"),
        outcome === "success" ? undefined : outcome === "edited" ? "newer" : "first",
      );
      NodeAssert.equal(!!store.getSnapshot().error, !confirmed);
    },
  );
}

NodeTest.test(
  "backgrounding during the post-send read does not mark a confirmed send interrupted",
  async (t) => {
    const started = Promise.withResolvers<void>();
    const read = Promise.withResolvers<Conversation>();
    let reads = 0;
    const store = createWorkspace(() =>
      mockClient({
        readThread: async (id) => {
          if (++reads !== 2) return conversation(id);
          started.resolve();
          return read.promise;
        },
      }),
    );
    t.after(store.pause);
    await store.resume();
    await store.select("a");
    store.setDraft("a", "sent");
    const result = store.send("a");
    await started.promise;
    store.pause();
    await store.resume();
    read.resolve(conversation("stale"));
    NodeAssert.equal(await result, true);
    NodeAssert.equal(store.getSnapshot().error, null);
    NodeAssert.equal(store.getSnapshot().drafts.has("a"), false);
    NodeAssert.deepEqual(store.getSnapshot().conversation, conversation("a"));
  },
);
