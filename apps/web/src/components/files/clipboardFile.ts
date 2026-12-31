import { AuthFilesystemReadScope, type EnvironmentId } from "@t3tools/contracts";

import { Schema } from "effect";

import { readEnvironmentScope, readPreparedConnection } from "~/state/session";

// Must match MAX_BYTES in src-tauri/src/commands/file_copy.rs.
const CLIPBOARD_FILE_BYTES = 32 * 1024 * 1024;

export class ClipboardFileError extends Schema.TaggedError<ClipboardFileError>()(
  "ClipboardFileError",
  { reason: Schema.Literals(["permission", "fetch", "too-large", "web-page"]) },
) {}

/** Only the active environment's signed asset endpoint may supply clipboard bytes. */
function assertAsset(environmentId: EnvironmentId, url: URL): void {
  if (!readEnvironmentScope(environmentId, AuthFilesystemReadScope)) {
    throw new ClipboardFileError({ reason: "permission" });
  }
  const base = readPreparedConnection(environmentId)?.httpBaseUrl;
  if (
    !base ||
    (url.protocol !== "https:" && url.protocol !== "http:") ||
    url.origin !== new URL(base).origin ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    !/^\/api\/assets\/[\w-]+\.[\w-]+\/[^/]+$/.test(url.pathname) ||
    /%2f|%5c|%00/i.test(url.pathname)
  ) {
    throw new ClipboardFileError({ reason: "fetch" });
  }
}

async function readBytes(response: Response, limit: number): Promise<Uint8Array> {
  if (!response.body) throw new ClipboardFileError({ reason: "fetch" });
  const reader = response.body.getReader();
  try {
    if (response.status === 401 || response.status === 403) {
      throw new ClipboardFileError({ reason: "permission" });
    }
    if (response.status !== 200 || response.redirected)
      throw new ClipboardFileError({ reason: "fetch" });
    if (/^text\/html(?:;|$)/i.test(response.headers.get("content-type") ?? "")) {
      throw new ClipboardFileError({ reason: "web-page" });
    }
    if (Number(response.headers.get("content-length")) > limit) {
      throw new ClipboardFileError({ reason: "too-large" });
    }
    // Streaming still enforces the decoded limit with compression or absent length headers.
    const chunks: Uint8Array[] = [];
    let size = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) throw new ClipboardFileError({ reason: "too-large" });
      chunks.push(value);
    }
    const bytes = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return bytes;
  } finally {
    void reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

export async function readClipboardFile(
  environmentId: EnvironmentId,
  source: string,
  signal: AbortSignal,
  limit = CLIPBOARD_FILE_BYTES,
): Promise<Uint8Array> {
  const url = new URL(source);
  assertAsset(environmentId, url);
  const response = await fetch(url, {
    credentials: "omit",
    redirect: "error",
    referrerPolicy: "no-referrer",
    cache: "no-store",
    signal,
  });
  const data = await readBytes(response, limit);
  // A grant may have been revoked, or the environment reconnected elsewhere, during a download.
  assertAsset(environmentId, url);
  return data;
}
