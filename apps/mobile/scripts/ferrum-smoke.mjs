// Run against the bundled server in a disposable home. Only the transport
// maps the private test address to loopback. No LAN interface is opened.
import * as NodeAssert from "node:assert/strict";
import * as NodeChildProcess from "node:child_process";
import * as NodeEvents from "node:events";
import * as NodeFSP from "node:fs/promises";
import * as NodeNet from "node:net";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import * as NodeTimersPromises from "node:timers/promises";
import { pair } from "../src/pairing.ts";
import { connect } from "../src/rpc.ts";

if (!process.argv[2]) throw new Error("Pass a path to the pinned Ferrum executable.");
const binary = NodePath.resolve(process.argv[2]);
const server = NodeNet.createServer().listen(0, "127.0.0.1");
await NodeEvents.once(server, "listening");
const { port } = server.address();
server.close();
await NodeEvents.once(server, "close");
const home = await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "not3-mobile-"));
const origin = "http://127.0.0.1:" + port;
const fake = "http://192.168.1.20:" + port;
const key = crypto.randomUUID();
const child = NodeChildProcess.spawn(
  binary,
  [
    "--mode",
    "desktop",
    "--bootstrap-fd",
    "0",
    "--no-browser",
    "true",
    "--base-dir",
    home,
    "--host",
    "127.0.0.1",
  ],
  {
    cwd: home,
    env: { HOME: home, PATH: "/usr/bin:/bin", SHELL: "/bin/sh", TMPDIR: home },
    stdio: ["pipe", "ignore", "ignore"],
  },
);
const stopped = NodeEvents.once(child, "exit");
let client;
try {
  child.stdin.end(
    JSON.stringify({
      host: "127.0.0.1",
      privateHosts: [],
      port,
      t3Home: home,
      desktopBootstrapToken: key,
      shellEnvironmentPrepared: true,
    }),
  );
  for (let i = 0; i < 100; i++) {
    try {
      if ((await fetch(origin + "/.well-known/t3/environment")).ok) break;
    } catch {
      await NodeTimersPromises.setTimeout(100);
    }
  }
  let cookie = "";
  async function post(path, body) {
    const response = await fetch(origin + path, {
      method: "POST",
      headers: { "Content-Type": "application/json", "x-t3-orchestration-protocol": "2", cookie },
      body: JSON.stringify(body),
    });
    NodeAssert.equal(response.status, 200, path);
    cookie = response.headers.get("set-cookie")?.split(";")[0] ?? cookie;
    return response.json();
  }
  await post("/api/auth/browser-session", { credential: key });
  const grant = await post("/api/auth/pairing-token", {});
  const remap = (url, init) => {
    NodeAssert.equal(new URL(url).origin, fake);
    return fetch(origin + new URL(url).pathname, init);
  };
  const session = await pair(fake, grant.credential, { isPad: true, fetch: remap });
  NodeAssert.ok(session.token);
  const workspaceRoot = NodePath.join(home, "project");
  await NodeFSP.mkdir(workspaceRoot);
  const projectId = "project:mobile",
    threadId = "thread:mobile";
  await post("/api/projects/mutate", {
    type: "project.create",
    commandId: crypto.randomUUID(),
    projectId,
    title: "Test",
    workspaceRoot,
  });
  const ticket = await post("/api/auth/websocket-ticket/rpc", {});
  const ws = new WebSocket(
    origin.replace("http", "ws") +
      "/ws?orchestrationProtocol=2&wsTicket=" +
      encodeURIComponent(ticket.ticket),
  );
  try {
    await NodeEvents.once(ws, "open");
    const payload = {
      type: "thread.create",
      commandId: crypto.randomUUID(),
      threadId,
      projectId,
      title: "Mobile",
      modelSelection: { instanceId: "codex", model: "fixture" },
      runtimeMode: "approval-required",
      interactionMode: "default",
      branch: null,
      worktreePath: null,
      createdBy: "user",
      creationSource: "web",
    };
    ws.send(
      JSON.stringify({
        _tag: "Request",
        id: 1,
        tag: "orchestration.dispatchCommand",
        payload,
        headers: [],
      }),
    );
    const [message] = await NodeEvents.once(ws, "message", { signal: AbortSignal.timeout(5000) });
    const reply = JSON.parse(message.data);
    NodeAssert.equal(reply.exit?._tag, "Success", JSON.stringify(reply).slice(0, 500));
  } finally {
    ws.close();
  }
  client = connect(session, {
    fetch: remap,
    socket: (url) => {
      NodeAssert.equal(new URL(url).host, new URL(fake).host);
      return new WebSocket(url.replace("192.168.1.20", "127.0.0.1"));
    },
  });
  const threads = await client.listThreads();
  NodeAssert.ok(threads.some((t) => t.id === threadId && t.title === "Mobile"));
  NodeAssert.deepEqual((await client.readThread(threadId)).messages, []);
  await client.send(threadId, "Test message");
  const conversation = await client.readThread(threadId);
  NodeAssert.ok(conversation.messages.some((m) => m.text === "Test message"));
  console.log("Pair, list, read, send and read back passed.");
} finally {
  client?.close();
  child.kill();
  const timer = setTimeout(() => child.kill("SIGKILL"), 5000);
  await stopped;
  clearTimeout(timer);
  await NodeFSP.rm(home, { recursive: true, force: true });
}
