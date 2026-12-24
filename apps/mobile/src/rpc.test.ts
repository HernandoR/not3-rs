import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { connect } from "./rpc.ts";
import type { Session } from "./types.ts";

const session: Session = {
  baseUrl: "http://100.64.2.3:41337",
  token: "session-secret",
  environmentId: "environment-1",
  label: "Studio",
};
type Frame = { _tag: string; id: number; tag: string; payload: Record<string, unknown> };

class Socket {
  readyState = 0;
  onopen?: () => void;
  onmessage?: (event: { data: string }) => void;
  onclose?: () => void;
  frames: Frame[] = [];
  didSend = () => {};
  constructor() {
    queueMicrotask(() => {
      if (this.readyState === 0) {
        this.readyState = 1;
        this.onopen?.();
      }
    });
  }
  send(data: string) {
    this.frames.push(JSON.parse(data));
    this.didSend();
  }
  close() {
    this.readyState = 3;
    this.onclose?.();
  }
  reply(frame: object) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
  exit(requestId: number, value: unknown) {
    this.reply({ _tag: "Exit", requestId, exit: { _tag: "Success", value } });
  }
}

function fixture() {
  const sockets: Socket[] = [];
  let sent = Promise.withResolvers<void>();
  const client = connect(session, {
    fetch: async (url, options) => {
      if (url === session.baseUrl + "/.well-known/t3/environment") {
        NodeAssert.equal(options.method, "GET");
        NodeAssert.equal(options.headers?.Authorization, undefined);
        return {
          ok: true,
          redirected: false,
          json: async () => ({
            environmentId: session.environmentId,
            orchestrationProtocolVersion: 2,
          }),
        };
      }
      NodeAssert.equal(url, session.baseUrl + "/api/auth/websocket-ticket/rpc");
      NodeAssert.equal(options.method, "POST");
      NodeAssert.equal(options.headers?.Authorization, "Bearer " + session.token);
      NodeAssert.equal(options.redirect, "error");
      return { ok: true, redirected: false, json: async () => ({ ticket: "temporary+/=" }) };
    },
    socket: (url) => {
      NodeAssert.equal(
        url,
        "ws://100.64.2.3:41337/ws?orchestrationProtocol=2&wsTicket=temporary%2B%2F%3D",
      );
      const socket = new Socket();
      socket.didSend = () => {
        sent.resolve();
        sent = Promise.withResolvers<void>();
      };
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
  });
  return { client, sockets, nextFrame: () => sent.promise };
}

const snapshot = {
  projects: [{ id: "p1", title: "Not3" }],
  threads: [
    { id: "t1", projectId: "p1", title: "Older", updatedAt: "2026-12-01" },
    { id: "t2", projectId: "p1", title: "Newer", updatedAt: "2026-12-02" },
  ],
};
const projection = {
  thread: { id: "t1" },
  messages: [
    { id: "m1", role: "user", text: "Check changes" },
    { id: "m2", role: "assistant", text: "Checking", streaming: true },
  ],
  turnItems: [
    {
      threadId: "t1",
      type: "approval_request",
      requestId: "a",
      requestKind: "command",
      prompt: "git diff",
      reason: "Review changes",
    },
    {
      threadId: "t1",
      type: "approval_request",
      requestId: "b",
      requestKind: "command",
      prompt: "git status",
    },
    {
      threadId: "t1",
      type: "approval_request",
      requestId: "c",
      requestKind: "command",
      prompt: "git log",
    },
  ],
  runtimeRequests: [
    { id: "a", status: "pending", kind: "command", responseCapability: { type: "live" } },
    { id: "b", status: "resolved", kind: "command", responseCapability: { type: "live" } },
    { id: "c", status: "pending", kind: "command", responseCapability: { type: "not_resumable" } },
    { id: "d", status: "pending", kind: "user_input", responseCapability: { type: "live" } },
  ],
};

NodeTest.test("rejects a tampered saved host before requesting a ticket", () => {
  NodeAssert.throws(() => connect({ ...session, baseUrl: "https://example.com" }), /private/);
});

NodeTest.test(
  "concurrent shell and thread reads share a ticket and handle out-of-order replies",
  async () => {
    const { client, sockets, nextFrame } = fixture();
    const list = client.listThreads();
    const detail = client.readThread("t1");
    await nextFrame();
    NodeAssert.equal(sockets.length, 1);
    const ws = sockets[0]!;
    NodeAssert.deepEqual(
      ws.frames.map((f) => f.tag),
      ["orchestration.subscribeShell", "orchestration.getThreadProjection"],
    );
    ws.exit(1, projection);
    ws.reply({ _tag: "Chunk", requestId: 0, values: [{ kind: "snapshot", snapshot }] });
    NodeAssert.deepEqual(await list, [
      { id: "t2", project: "Not3", title: "Newer" },
      { id: "t1", project: "Not3", title: "Older" },
    ]);
    const conversation = await detail;
    NodeAssert.deepEqual(
      conversation.messages.map((message) => message.text),
      ["Check changes", "Checking"],
    );
    NodeAssert.deepEqual(conversation.approvals, [
      { id: "a", title: "Run command", detail: "git diff\nReview changes" },
    ]);
    NodeAssert.deepEqual(ws.frames[2], { _tag: "Ack", requestId: 0 });
    client.close();
    NodeAssert.equal(ws.readyState, 3);
  },
);

NodeTest.test(
  "sends mobile text and explicit single-use decisions, without upgrading permissions",
  async () => {
    const { client, sockets, nextFrame } = fixture();
    const send = client.send("t1", "hello");
    await nextFrame();
    const ws = sockets[0]!;
    const message = ws.frames[0]!;
    NodeAssert.equal(message.tag, "orchestration.dispatchCommand");
    NodeAssert.deepEqual(message.payload, {
      commandId: message.payload.commandId,
      messageId: message.payload.commandId,
      threadId: "t1",
      type: "message.dispatch",
      createdBy: "user",
      creationSource: "mobile",
      attachments: [],
      text: "hello",
      dispatchMode: { type: "queue_after_active" },
    });
    ws.exit(message.id, { sequence: 11 });
    await send;
    for (const allow of [true, false]) {
      const decision = client.approve("t1", "a", allow);
      await nextFrame();
      const frame = ws.frames.at(-1)!;
      NodeAssert.notEqual(frame.payload.commandId, message.payload.commandId);
      NodeAssert.deepEqual(frame.payload, {
        commandId: frame.payload.commandId,
        threadId: "t1",
        type: "runtime-request.respond",
        requestId: "a",
        decision: allow ? "accept" : "decline",
      });
      ws.exit(frame.id, { sequence: 12 });
      await decision;
    }
    client.close();
  },
);

NodeTest.test(
  "lost answers never cause an automatic resend or leak an old response into a new connection",
  async () => {
    const { client, sockets, nextFrame } = fixture();
    const send = client.send("t1", "hello");
    await nextFrame();
    sockets[0]!.close();
    await NodeAssert.rejects(send, /Connection lost/);
    const refresh = client.readThread("t1");
    await nextFrame();
    const ws = sockets[1]!;
    NodeAssert.equal(ws.frames.length, 1);
    NodeAssert.equal(ws.frames[0]?.tag, "orchestration.getThreadProjection");
    sockets[0]!.exit(1, projection);
    ws.reply({
      _tag: "Exit",
      requestId: 1,
      exit: { _tag: "Failure", cause: [{ error: { message: "Thread missing" } }] },
    });
    await NodeAssert.rejects(refresh, /Thread missing/);
    const waiting = client.readThread("t1");
    client.close();
    await NodeAssert.rejects(waiting, /Disconnected/);
    await NodeAssert.rejects(client.send("t1", "again"), /Disconnected/);
    NodeAssert.equal(sockets.length, 2);
  },
);

NodeTest.test(
  "keeps the shell live, merges identity snapshots, and replaces state on resync",
  async () => {
    const { client, sockets, nextFrame } = fixture();
    const first = client.listThreads();
    const second = client.listThreads();
    await nextFrame();
    const ws = sockets[0]!;
    const emit = (...values: object[]) => ws.reply({ _tag: "Chunk", requestId: 0, values });
    emit(
      { kind: "snapshot", snapshot },
      {
        kind: "snapshot",
        resolvedRepositoryIdentityRoots: ["/tmp"],
        snapshot: { projects: snapshot.projects, threads: [] },
      },
    );
    NodeAssert.equal((await first).length, 2);
    NodeAssert.equal(await first, await second);
    emit(
      { kind: "thread.removed", threadId: "t2" },
      { kind: "thread.updated", thread: { ...snapshot.threads[0], title: "Renamed" } },
      { kind: "project.updated", project: { id: "p1", title: "Studio" } },
    );
    NodeAssert.deepEqual(await client.listThreads(), [
      { id: "t1", title: "Renamed", project: "Studio" },
    ]);
    emit({ kind: "snapshot", snapshot: { projects: [], threads: [] } });
    NodeAssert.deepEqual(await client.listThreads(), []);
    NodeAssert.deepEqual(
      ws.frames.map((f) => f._tag),
      ["Request", "Ack", "Ack", "Ack"],
    );
    ws.close();
    const again = client.listThreads();
    await nextFrame();
    sockets[1]!.reply({ _tag: "Chunk", requestId: 1, values: [{ kind: "snapshot", snapshot }] });
    NodeAssert.equal((await again).length, 2);
    client.close();
  },
);

NodeTest.test(
  "does not disclose the stored bearer to a different environment at the paired address",
  async () => {
    const paths: string[] = [];
    const client = connect(session, {
      fetch: async (url, options) => {
        paths.push(url);
        NodeAssert.equal(options.headers?.Authorization, undefined);
        return {
          ok: true,
          redirected: false,
          json: async () => ({
            environmentId: "replacement",
            orchestrationProtocolVersion: 2,
          }),
        };
      },
    });
    await NodeAssert.rejects(client.listThreads(), /no longer matches/);
    NodeAssert.deepEqual(paths, [session.baseUrl + "/.well-known/t3/environment"]);
    client.close();
  },
);

NodeTest.test("shows hook details and warnings and withholds malformed approvals", async (t) => {
  const { client, sockets, nextFrame } = fixture();
  t.after(() => client.close());
  const hooks = {
    branch: "main",
    files: [".git/hooks/pre-push"],
    commands: [{ name: "check", command: "just test" }],
  };
  const options = [
    { decision: "accept", label: "Allow once", warning: "Runs local code" },
    { decision: "decline", label: "Decline", warning: "Stops push" },
  ];
  const read = async (pushHooks: unknown, choices: unknown) => {
    const sent = nextFrame();
    const detail = client.readThread("t1");
    await sent;
    const socket = sockets[0]!;
    const request = socket.frames.findLast(
      (frame) => frame.tag === "orchestration.getThreadProjection",
    )!;
    socket.exit(request.id, {
      ...projection,
      turnItems: [
        { ...projection.turnItems[0], prompt: "Run hooks?", pushHooks, options: choices },
      ],
    });
    return (await detail).approvals;
  };
  NodeAssert.deepEqual(await read(hooks, options), [
    {
      id: "a",
      title: "Run command",
      detail:
        "Run hooks?\nReview changes\nBranch: main\nHook file: .git/hooks/pre-push\ncheck: just test\nAllow once warning: Runs local code\nDecline warning: Stops push",
    },
  ]);
  NodeAssert.deepEqual(await read({ ...hooks, commands: [{ name: "missing" }] }, options), []);
  NodeAssert.deepEqual(await read(hooks, []), []);
  NodeAssert.deepEqual(await read(hooks, options.slice(0, 1)), []);
  NodeAssert.deepEqual(await read(hooks, [{ ...options[0], warning: 42 }, options[1]]), []);
});
