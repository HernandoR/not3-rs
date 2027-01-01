import { describe, expect, it, vi } from "vite-plus/test";
import { readAttachmentBlob } from "./attachmentBlob";
import { localFileUrl } from "../components/files/archiveImageUrl";
import { PROVIDER_SEND_TURN_MAX_FILE_BYTES } from "@t3tools/contracts";

describe("bounded attachment reads", () => {
  it("cancels before consuming a body that advertises too many bytes", async () => {
    const cancel = vi.fn();
    const response = new Response(new ReadableStream({ cancel }), {
      headers: { "Content-Length": "4" },
    });
    await expect(readAttachmentBlob(response, "big.bin", 3)).rejects.toThrow("3 bytes");
    expect(cancel).toHaveBeenCalledOnce();
  });

  it("checks chunks when the length is absent and preserves the type at the exact limit", async () => {
    const cancel = vi.fn();
    const response = new Response(
      new ReadableStream({
        start(controller) {
          controller.enqueue(new Uint8Array([1, 2]));
          controller.enqueue(new Uint8Array([3, 4]));
        },
        cancel,
      }),
    );
    await expect(readAttachmentBlob(response, "large.bin", 3)).rejects.toThrow("large.bin");
    expect(cancel).toHaveBeenCalledOnce();
    const allowed = await readAttachmentBlob(
      new Response("abc", { headers: { "Content-Type": "text/plain" } }),
      "small.txt",
      3,
    );
    expect(allowed.type).toBe("text/plain");
    expect(await allowed.text()).toBe("abc");
  });

  it("does not read a large local SVG to render an inline thumbnail", async () => {
    const file = new File(["svg"], "large.svg", { type: "image/svg+xml" });
    Object.defineProperty(file, "size", { value: PROVIDER_SEND_TURN_MAX_FILE_BYTES + 1 });
    const read = vi.spyOn(file, "arrayBuffer");
    await expect(localFileUrl(file, file.name)).rejects.toThrow(RangeError);
    expect(read).not.toHaveBeenCalled();
  });
});
