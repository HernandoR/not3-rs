import type { EnvironmentId } from "@t3tools/contracts";
import { voiceMessageDuration } from "@t3tools/shared/speech";
import type { ComposerFileAttachment } from "../composerDraftStore";

// The server deletes pending uploads after a day, and an in-app recording has no original file
// to attach again, so its bytes stay here (too large for the localStorage drafts) until
// no draft or stashed prompt names it.
const DATABASE_NAME = "t3code:voice-recordings";
const STORE_NAME = "recordings";
// Another tab may have saved a recording its draft has not persisted yet.
const PRUNE_MIN_AGE_MS = 60 * 60 * 1000;

interface StoredRecording {
  readonly bytes: ArrayBuffer;
  readonly name: string;
  readonly type: string;
  readonly lastModified: number;
  readonly savedAt: number;
  readonly environmentId: EnvironmentId;
}

// A read or discard can arrive while the recorder's File is still being converted to bytes.
const pendingWrites = new Map<string, Promise<unknown>>();
let database: Promise<IDBDatabase> | undefined;

function openDatabase() {
  return (database ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open(DATABASE_NAME, 1);
    request.addEventListener("upgradeneeded", () => {
      request.result.createObjectStore(STORE_NAME).createIndex("savedAt", "savedAt");
    });
    request.addEventListener("success", () => {
      const db = request.result;
      const forget = () => {
        database = undefined;
        db.close();
      };
      db.addEventListener("close", forget);
      db.addEventListener("versionchange", forget);
      resolve(db);
    });
    request.addEventListener("error", () => {
      database = undefined;
      reject(request.error);
    });
  }));
}

async function withStore<A>(
  mode: IDBTransactionMode,
  use: (store: IDBObjectStore) => IDBRequest<A> | void,
): Promise<A | undefined> {
  const transaction = (await openDatabase()).transaction(STORE_NAME, mode);
  const request = use(transaction.objectStore(STORE_NAME));
  await new Promise<void>((resolve, reject) => {
    transaction.addEventListener("complete", () => resolve());
    transaction.addEventListener("abort", () => reject(transaction.error));
    transaction.addEventListener("error", () => reject(transaction.error));
  });
  return request?.result;
}

async function referencedRecordingIds(): Promise<Set<string>> {
  const [{ readStoredComposerDrafts, useComposerDraftStore }, { usePromptStashStore }] =
    await Promise.all([import("../composerDraftStore"), import("../promptStashStore")]);
  const ids = new Set<string>();
  for (const draft of Object.values(useComposerDraftStore.getState().draftsByThreadKey)) {
    for (const file of draft.files) ids.add(file.id);
  }
  // Other tabs' drafts reach this tab only through storage.
  for (const draft of readStoredComposerDrafts()) {
    for (const file of draft.files ?? []) ids.add(file.id);
  }
  for (const entry of usePromptStashStore.getState().entries) {
    for (const file of entry.files ?? []) ids.add(file.id);
  }
  return ids;
}

async function pruneRecordings(now: number): Promise<void> {
  const keep = await referencedRecordingIds();
  await withStore("readwrite", (store) => {
    // Do not deserialize every audio buffer just to find stale keys.
    const request = store
      .index("savedAt")
      .openKeyCursor(IDBKeyRange.upperBound(now - PRUNE_MIN_AGE_MS, true));
    request.addEventListener("success", () => {
      const cursor = request.result;
      if (!cursor) return;
      if (!keep.has(String(cursor.primaryKey))) store.delete(cursor.primaryKey);
      cursor.continue();
    });
  });
}

/** A local attachment id survives reload. Never locate a recording by a user-supplied filename. */
export async function saveVoiceRecording(
  attachment: ComposerFileAttachment,
  environmentId: EnvironmentId,
): Promise<void> {
  const file = attachment.file;
  if (!file || typeof indexedDB === "undefined" || voiceMessageDuration(attachment) === null)
    return;
  // WebKit can reject File and Blob values in IndexedDB even when binary data is allowed.
  const now = Date.now();
  const write = file.arrayBuffer().then((bytes) => {
    const entry: StoredRecording = {
      bytes,
      name: file.name,
      type: file.type,
      lastModified: file.lastModified,
      environmentId,
      savedAt: now,
    };
    return withStore("readwrite", (store) => store.put(entry, attachment.id));
  });
  pendingWrites.set(attachment.id, write);
  try {
    await write;
    await pruneRecordings(now);
  } catch {
    // Storage can be denied or full. The original File is still available to this draft.
  } finally {
    if (pendingWrites.get(attachment.id) === write) pendingWrites.delete(attachment.id);
  }
}

export async function readVoiceRecording(
  attachment: Pick<ComposerFileAttachment, "id" | "name" | "sizeBytes" | "mimeType">,
  environmentId: EnvironmentId,
): Promise<File | null> {
  if (typeof indexedDB === "undefined" || voiceMessageDuration(attachment) === null) return null;
  try {
    await pendingWrites.get(attachment.id);
    const entry = (await withStore("readonly", (store) => store.get(attachment.id))) as
      | StoredRecording
      | undefined;
    if (
      entry?.environmentId !== environmentId ||
      !(entry.bytes instanceof ArrayBuffer) ||
      entry.bytes.byteLength !== attachment.sizeBytes ||
      entry.name !== attachment.name ||
      entry.type !== attachment.mimeType
    )
      return null;
    return new File([entry.bytes], entry.name, {
      type: entry.type,
      lastModified: entry.lastModified,
    });
  } catch {
    return null;
  }
}

export async function forgetVoiceRecording(attachment: ComposerFileAttachment): Promise<void> {
  if (typeof indexedDB === "undefined" || voiceMessageDuration(attachment) === null) return;
  await pendingWrites.get(attachment.id)?.catch(() => undefined);
  await withStore("readwrite", (store) => store.delete(attachment.id)).catch(() => undefined);
}
