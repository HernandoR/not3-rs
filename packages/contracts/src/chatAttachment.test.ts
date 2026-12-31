import { assert, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

import { AgentAttachmentCreateUploadUrlInput, AttachmentCreateUploadUrlInput } from "./assets.ts";
import {
  AgentChatFileAttachment,
  ChatAttachment,
  PROVIDER_SEND_TURN_MAX_DIRECT_FILE_BYTES,
  PROVIDER_SEND_TURN_MAX_FILE_BYTES,
} from "./chatAttachment.ts";

const isUploadGrant = Schema.is(AttachmentCreateUploadUrlInput);
const isAgentUploadGrant = Schema.is(AgentAttachmentCreateUploadUrlInput);
const isAgentFile = Schema.is(AgentChatFileAttachment);
const decodeAttachmentSync = Schema.decodeUnknownSync(ChatAttachment);
const decodeAttachment = Schema.decodeUnknownEffect(ChatAttachment);
const encodeAttachment = Schema.encodeEffect(ChatAttachment);

it.effect("tolerates attachment types from newer builds", () =>
  Effect.gen(function* () {
    const attachment = yield* decodeAttachment({
      type: "somethingnew",
      id: "thread-1-00000000-0000-4000-8000-000000000003-glb",
      name: "scene.glb",
      mimeType: "model/gltf-binary",
      sizeBytes: 12,
    });
    assert.strictEqual(attachment.type, "somethingnew");
  }),
);

it.effect("writes a file past the usual cap in a form older readers accept", () =>
  Effect.gen(function* () {
    const sizeBytes = 300 * 1024 * 1024;
    const file = {
      type: "file" as const,
      id: "thread-1-00000000-0000-4000-8000-000000000004-mp4",
      name: "recording.mp4",
      mimeType: "video/mp4",
      sizeBytes,
    };
    const wire = yield* encodeAttachment(file);
    // Older readers reject the whole thread when `sizeBytes` is past the cap they know.
    assert.deepStrictEqual(wire, {
      ...file,
      sizeBytes: PROVIDER_SEND_TURN_MAX_FILE_BYTES,
      fullSizeBytes: sizeBytes,
    });
    assert.deepStrictEqual(yield* decodeAttachment(wire), file);
  }),
);

it("keeps direct uploads within 2 GiB and agent files within 50 MiB", () => {
  const grant = {
    type: "file",
    name: "session.mp4",
    mimeType: "video/mp4",
    sizeBytes: PROVIDER_SEND_TURN_MAX_DIRECT_FILE_BYTES,
  };
  const id = "thread-1-00000000-0000-4000-8000-000000000004-mp4";
  assert.isTrue(isUploadGrant(grant));
  assert.isFalse(isUploadGrant({ ...grant, sizeBytes: grant.sizeBytes + 1 }));
  assert.isFalse(isAgentUploadGrant(grant));
  assert.isFalse(isAgentFile({ ...grant, id }));
  assert.isTrue(
    isAgentUploadGrant({
      ...grant,
      sizeBytes: PROVIDER_SEND_TURN_MAX_FILE_BYTES,
    }),
  );
  assert.isTrue(
    isAgentFile({
      ...grant,
      id,
      sizeBytes: PROVIDER_SEND_TURN_MAX_FILE_BYTES,
    }),
  );
  const legacy = { ...grant, id, sizeBytes: PROVIDER_SEND_TURN_MAX_FILE_BYTES };
  assert.deepStrictEqual(decodeAttachmentSync(legacy), legacy);
  assert.throws(() => decodeAttachmentSync({ ...legacy, fullSizeBytes: grant.sizeBytes + 1 }));
});
