import { describe, expect, it } from "@effect/vitest";
import {
  EnvironmentId,
  PROVIDER_SEND_TURN_MAX_DIRECT_FILE_BYTES,
  PROVIDER_SEND_TURN_MAX_FILE_BYTES,
  type AttachmentCreateUploadUrlInput,
  type AttachmentCreateUploadUrlResult,
  type AttachmentDeleteInput,
} from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import { AtomRegistry } from "effect/reactivity";

import type { AtomCommand } from "./runtime.ts";
import {
  directFileAttachmentUploadBytes,
  runAttachmentUploadCycle,
  uploadTooLargeMessage,
} from "./attachments.ts";

const environmentId = EnvironmentId.make("environment-1");
const registry = {} as AtomRegistry.AtomRegistry;

type CreateUploadUrlCommand = AtomCommand<
  { readonly environmentId: EnvironmentId; readonly input: AttachmentCreateUploadUrlInput },
  AttachmentCreateUploadUrlResult,
  never
>;

type RemoveCommand = AtomCommand<
  { readonly environmentId: EnvironmentId; readonly input: AttachmentDeleteInput },
  unknown,
  never
>;

function makeCreateUploadUrl(attachmentId: string): CreateUploadUrlCommand {
  return {
    label: "test:create-upload-url",
    run: () =>
      Effect.succeed({
        attachmentId,
        relativeUrl: `/api/attachments/upload/${attachmentId}`,
        expiresAt: 1,
      }),
  };
}

const removeCalls: string[] = [];
const remove: RemoveCommand = {
  label: "test:remove",
  run: (_registry, input) =>
    Effect.sync(() => {
      removeCalls.push(input.input.attachmentId);
    }),
};

const uploadInput: AttachmentCreateUploadUrlInput = {
  type: "file",
  name: "report.pdf",
  mimeType: "application/pdf",
  sizeBytes: 3,
};

describe("runAttachmentUploadCycle", () => {
  it.effect("aborts the transfer and deletes the fresh mint when interrupted", () =>
    Effect.gen(function* () {
      removeCalls.length = 0;
      const transferStarted = Promise.withResolvers<void>();
      let aborted = false;
      const cycle = yield* Effect.forkChild(
        runAttachmentUploadCycle({
          registry,
          createUploadUrl: makeCreateUploadUrl("pending-cancelled"),
          remove,
          environmentId,
          upload: uploadInput,
          resolveUploadUrl: () => "https://environment.test/upload",
          transport: () =>
            Effect.callback<void>(() => {
              transferStarted.resolve();
              return Effect.sync(() => {
                aborted = true;
              });
            }),
        }),
      );
      yield* Effect.promise(() => transferStarted.promise);
      yield* Fiber.interrupt(cycle);

      expect(aborted).toBe(true);
      expect(removeCalls).toEqual(["pending-cancelled"]);
    }),
  );

  it.effect("keeps the minted id on transfer failure so the caller can retry or release", () =>
    Effect.gen(function* () {
      removeCalls.length = 0;
      const result = yield* runAttachmentUploadCycle({
        registry,
        createUploadUrl: makeCreateUploadUrl("pending-failed"),
        remove,
        environmentId,
        upload: uploadInput,
        resolveUploadUrl: () => "https://environment.test/upload",
        transport: () => Effect.fail({ _tag: "UploadRejected", status: 413 } as const),
      });

      expect(result).toMatchObject({
        status: "failed",
        step: "transfer",
        attachmentId: "pending-failed",
      });
      expect(removeCalls).toEqual([]);
    }),
  );
});

describe("file upload limits", () => {
  const direct = PROVIDER_SEND_TURN_MAX_DIRECT_FILE_BYTES;
  const usual = PROVIDER_SEND_TURN_MAX_FILE_BYTES;

  it("accepts the lower of the advertised limit and the current route limit", () => {
    expect(directFileAttachmentUploadBytes(direct + 1, true)).toBe(direct);
    expect(directFileAttachmentUploadBytes(direct, false)).toBe(usual);
    expect(directFileAttachmentUploadBytes(usual, true)).toBe(usual);
    expect(directFileAttachmentUploadBytes(1024, false)).toBe(1024);
  });

  it("only suggests switching routes for files a direct route can take", () => {
    const file = { name: "bundle.zip", sizeBytes: usual + 1 };
    expect(uploadTooLargeMessage(file, usual, "t3-connect")).toContain("T3 Connect");
    expect(uploadTooLargeMessage(file, usual, "other")).toContain("Tailscale");
    expect(uploadTooLargeMessage(file, 1024, "other")).not.toContain("Tailscale");
    expect(uploadTooLargeMessage(file, usual, null)).not.toContain("Tailscale");
    expect(uploadTooLargeMessage({ ...file, sizeBytes: direct + 1 }, usual, "other")).not.toContain(
      "Tailscale",
    );
  });
});
