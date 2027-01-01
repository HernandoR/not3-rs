import { PROVIDER_SEND_TURN_MAX_FILE_BYTES } from "@t3tools/contracts";
import { fileAttachmentTooLargeMessage } from "@t3tools/client-runtime/state/attachments";
import { m } from "../i18n/messages";

/** Only local Files can stream straight to the server. Cap reads that have to build a new Blob. */
export async function readAttachmentBlob(
  response: Response,
  name: string,
  limit = PROVIDER_SEND_TURN_MAX_FILE_BYTES,
): Promise<Blob> {
  const oversized = () => new Error(fileAttachmentTooLargeMessage(name, limit, m));
  if (Number(response.headers.get("Content-Length")) > limit) {
    await response.body?.cancel().catch(() => undefined);
    throw oversized();
  }
  if (!response.body) return new Blob();
  const reader = response.body.getReader();
  const chunks: Uint8Array<ArrayBuffer>[] = [];
  let received = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      received += value.byteLength;
      if (received > limit) throw oversized();
      chunks.push(value);
    }
  } finally {
    await reader.cancel().catch(() => undefined);
  }
  return new Blob(chunks, { type: response.headers.get("Content-Type") ?? "" });
}

/** Use a fresh, download-only signed URL so the browser can save directly to disk. */
export function downloadSignedAttachment(url: string, name: string): void {
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = name;
  anchor.referrerPolicy = "no-referrer";
  anchor.click();
}
