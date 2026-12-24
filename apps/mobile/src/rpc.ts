// Ferrum 0.1.15, orchestration protocol v2. As in mobile's threadOutboxDelivery,
// leave mutations with unknown outcomes to the user to reconcile after reconnect.
import { requestPrivateJson, validateBaseUrl } from "./pairing.ts";
import type { Conversation, MobileClient, Session } from "./types.ts";

import { ShellIndex, isRow, rows, string, type Row } from "./rpcShell.ts";

const approvalLabels = new Map([
  ["command", "Run command"],
  ["file-read", "Read file"],
  ["file-change", "Change files"],
  ["permission", "Grant permission"],
  ["mcp-elicitation", "MCP request"],
]);

function nonempty(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function approvalDetail(item: Row): string | null {
  const parts = [item.appName, item.prompt, item.reason].filter(nonempty);
  if (!parts.length) return null;
  const hooks = item.pushHooks;
  if (hooks !== undefined) {
    if (
      !isRow(hooks) ||
      !nonempty(hooks.branch) ||
      !Array.isArray(hooks.files) ||
      !hooks.files.every(nonempty) ||
      !Array.isArray(hooks.commands) ||
      !(hooks.files.length || hooks.commands.length)
    )
      return null;
    parts.push("Branch: " + hooks.branch);
    for (const file of hooks.files) parts.push("Hook file: " + file);
    for (const entry of hooks.commands) {
      if (!isRow(entry) || !nonempty(entry.name) || !nonempty(entry.command)) return null;
      parts.push(entry.name + ": " + entry.command);
    }
  }
  if (item.options !== undefined) {
    if (!Array.isArray(item.options)) return null;
    const decisions = new Set<string>();
    for (const option of item.options) {
      if (!isRow(option) || !nonempty(option.decision) || !nonempty(option.label)) return null;
      decisions.add(option.decision);
      if (option.warning !== undefined) {
        if (!nonempty(option.warning)) return null;
        parts.push(option.label + " warning: " + option.warning);
      }
    }
    if (decisions.size && (!decisions.has("accept") || !decisions.has("decline"))) return null;
  }
  return parts.join("\n");
}

function readProjection(threadId: string, projection: unknown): Conversation {
  if (!isRow(projection) || !isRow(projection.thread) || projection.thread.id !== threadId) {
    throw new Error("Unexpected thread response.");
  }
  // The request record owns status and resumability. The turn item owns the
  // actual prompt. Do not offer an approval when either half is missing.
  const items = new Map<string, Row>();
  for (const item of rows(projection.turnItems)) {
    if (item.type === "approval_request" && item.threadId === threadId) {
      items.set(string(item.requestId), item);
    }
  }
  const approvals: Conversation["approvals"] = [];
  for (const request of rows(projection.runtimeRequests)) {
    if (
      request.status !== "pending" ||
      !isRow(request.responseCapability) ||
      request.responseCapability.type !== "live"
    )
      continue;
    const id = string(request.id);
    const item = items.get(id);
    const title = approvalLabels.get(string(request.kind));
    if (!item || !title || item.requestKind !== request.kind) continue;
    const detail = approvalDetail(item);
    if (detail) approvals.push({ id, title, detail });
  }
  const messages = rows(projection.messages).map((message) => ({
    id: string(message.id),
    text: string(message.text),
    role: string(message.role),
  }));
  return { approvals, messages };
}

async function newId(): Promise<string> {
  if (globalThis.crypto?.randomUUID) return globalThis.crypto.randomUUID();
  return (await import("expo-crypto")).randomUUID();
}

type Pending = {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
};

export function connect(
  session: Session,
  transport?: {
    fetch: Parameters<typeof requestPrivateJson>[3];
    socket?: (url: string) => WebSocket;
  },
): MobileClient {
  const base = validateBaseUrl(session.baseUrl);
  const lifetime = new AbortController();
  let socket: WebSocket | undefined;
  let opening: Promise<WebSocket> | undefined;
  let nextId = 0;
  let shellId: number | undefined;
  let shell: Promise<ShellIndex> | undefined;
  let index = new ShellIndex();
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  const pending = new Map<number, Pending>();

  const disconnect = (reason: Error) => {
    const previous = socket;
    socket = undefined;
    clearInterval(heartbeat);
    shell = undefined;
    shellId = undefined;
    index = new ShellIndex();
    previous?.close();
    for (const call of pending.values()) {
      clearTimeout(call.timer);
      call.reject(reason);
    }
    pending.clear();
  };

  function receive(ws: WebSocket, data: unknown) {
    if (ws !== socket) return;
    try {
      const frame: unknown = JSON.parse(string(data));
      if (!isRow(frame)) throw new Error();
      if (frame._tag === "Defect") throw new Error();
      if (typeof frame.requestId !== "number") return;
      const id = frame.requestId;
      const call = pending.get(id);
      if (frame._tag === "Chunk" && id === shellId) {
        index.apply(frame.values);
        ws.send(JSON.stringify({ _tag: "Ack", requestId: id }));
        if (!call) return;
        call.resolve(index);
      } else if (frame._tag === "Exit" && isRow(frame.exit)) {
        if (id === shellId) {
          if (!call || frame.exit._tag === "Success") throw new Error();
          shellId = undefined;
        }
        if (!call) return;
        if (frame.exit._tag === "Success") {
          call.resolve(frame.exit.value);
        } else {
          const cause = Array.isArray(frame.exit.cause) ? frame.exit.cause[0] : null;
          const detail = isRow(cause) && isRow(cause.error) ? cause.error.message : null;
          call.reject(
            new Error(typeof detail === "string" ? detail : "The server rejected the request."),
          );
        }
      } else throw new Error();
      clearTimeout(call.timer);
      pending.delete(id);
    } catch {
      disconnect(new Error("Unexpected response from the server."));
    }
  }

  async function open(): Promise<WebSocket> {
    const { signal } = lifetime;
    // An address may have been reassigned since pairing. Check the public
    // descriptor before presenting stored credentials on every new socket.
    const descriptor = await requestPrivateJson(
      base,
      "/.well-known/t3/environment",
      { method: "GET", signal },
      transport?.fetch,
    );
    if (signal.aborted) throw new Error("Disconnected.");
    if (
      !isRow(descriptor) ||
      descriptor.environmentId !== session.environmentId ||
      descriptor.orchestrationProtocolVersion !== 2
    ) {
      throw new Error("This address no longer matches the paired environment.");
    }
    const response = await requestPrivateJson(
      base,
      "/api/auth/websocket-ticket/rpc",
      {
        method: "POST",
        headers: { Authorization: "Bearer " + session.token },
        signal,
      },
      transport?.fetch,
    );
    if (signal.aborted) throw new Error("Disconnected.");
    if (!isRow(response) || typeof response.ticket !== "string" || !response.ticket) {
      throw new Error("Missing connection ticket.");
    }
    const url =
      base.replace(/^http/, "ws") +
      "/ws?orchestrationProtocol=2&wsTicket=" +
      encodeURIComponent(response.ticket);
    return new Promise((resolve, reject) => {
      const ws = transport?.socket?.(url) ?? new WebSocket(url);
      socket = ws;
      const fail = () => {
        clearTimeout(timer);
        signal.removeEventListener("abort", fail);
        const reason = new Error("Connection lost. Refresh before retrying a pending action.");
        if (socket === ws) disconnect(reason);
        reject(reason);
      };
      const timer = setTimeout(fail, 15_000);
      signal.addEventListener("abort", fail);
      ws.onclose = fail;
      ws.onerror = fail;
      ws.onopen = () => {
        clearTimeout(timer);
        signal.removeEventListener("abort", fail);
        if (ws !== socket) return;
        // A silent socket can otherwise serve a stale cached shell indefinitely.
        let awaitingPong = false;
        heartbeat = setInterval(() => {
          if (awaitingPong) return fail();
          awaitingPong = true;
          try {
            ws.send(JSON.stringify({ _tag: "Ping" }));
          } catch {
            fail();
          }
        }, 20_000);
        ws.onmessage = (event) => {
          awaitingPong = false;
          receive(ws, event.data);
        };
        resolve(ws);
      };
    });
  }

  async function request(tag: string, payload: Row): Promise<unknown> {
    if (lifetime.signal.aborted) throw new Error("Disconnected.");
    const ws =
      socket?.readyState === 1
        ? socket
        : await (opening ??= open().finally(() => {
            opening = undefined;
          }));
    if (ws !== socket || ws.readyState !== 1) throw new Error("Disconnected.");
    return new Promise((resolve, reject) => {
      const id = nextId++;
      if (tag === "orchestration.subscribeShell") shellId = id;
      const timer = setTimeout(() => {
        disconnect(new Error("Server timed out. Refresh before retrying a pending action."));
      }, 30_000);
      pending.set(id, { resolve, reject, timer });
      try {
        ws.send(JSON.stringify({ _tag: "Request", id, tag, payload, headers: [] }));
      } catch {
        disconnect(new Error("Could not send the request."));
      }
    });
  }

  return {
    async listThreads() {
      shell ??= request("orchestration.subscribeShell", {}).then((snapshot) => {
        if (snapshot !== index) throw new Error("Disconnected.");
        return index;
      });
      const current = shell;
      try {
        return (await current).list();
      } catch (error) {
        if (current === shell) shell = undefined;
        throw error;
      }
    },
    async readThread(threadId) {
      return readProjection(
        threadId,
        await request("orchestration.getThreadProjection", { threadId }),
      );
    },
    async send(threadId, text) {
      if (!text.trim()) throw new Error("Enter a message.");
      const commandId = await newId();
      await request("orchestration.dispatchCommand", {
        type: "message.dispatch",
        threadId,
        text,
        commandId,
        messageId: commandId,
        createdBy: "user",
        creationSource: "mobile",
        attachments: [],
        dispatchMode: { type: "queue_after_active" },
      });
    },
    async approve(threadId, requestId, allow) {
      await request("orchestration.dispatchCommand", {
        type: "runtime-request.respond",
        threadId,
        requestId,
        commandId: await newId(),
        decision: allow ? "accept" : "decline",
      });
    },
    close() {
      lifetime.abort();
      disconnect(new Error("Disconnected."));
    },
  };
}
