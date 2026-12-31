import { EnvironmentId } from "@t3tools/contracts";
import { encodeSpeechWav } from "@t3tools/shared/speech";
import { expect, it, vi } from "vite-plus/test";
import {
  forgetVoiceRecording,
  readVoiceRecording,
  saveVoiceRecording,
} from "./voiceRecordingStore";

const environment = EnvironmentId.make("recording-environment");
const bytes = encodeSpeechWav(new Float32Array([0.5, -0.5]));

function recording(id: string) {
  const file = new File([bytes], "recording-1711111111111.wav", {
    type: "audio/wav",
    lastModified: 1711111111111,
  });
  return {
    id,
    type: "file" as const,
    name: file.name,
    mimeType: file.type,
    sizeBytes: file.size,
    file,
  };
}

it("recovers only the same local recording in the original environment and deletes it on discard", async () => {
  const attachment = recording("voice-recording-persistence-test");
  await saveVoiceRecording(attachment, environment);
  const persisted = { ...attachment, file: null };
  try {
    const restored = await readVoiceRecording(persisted, environment);
    expect(restored).toBeInstanceOf(File);
    expect(restored?.name).toBe(attachment.name);
    expect(restored?.type).toBe(attachment.mimeType);
    expect(restored?.lastModified).toBe(attachment.file.lastModified);
    expect(new Uint8Array(await restored!.arrayBuffer())).toEqual(bytes);
    expect(await readVoiceRecording({ ...persisted, name: "Voice.wav" }, environment)).toBeNull();
    expect(await readVoiceRecording({ ...persisted, id: "different" }, environment)).toBeNull();
    expect(await readVoiceRecording({ ...persisted, sizeBytes: 100 }, environment)).toBeNull();
    expect(await readVoiceRecording(persisted, EnvironmentId.make("another"))).toBeNull();
  } finally {
    await forgetVoiceRecording(persisted);
  }
  expect(await readVoiceRecording(persisted, environment)).toBeNull();
});

it("orders an immediate read and discard behind a pending binary write", async () => {
  const attachment = recording("pending");
  const buffer = Promise.withResolvers<ArrayBuffer>();
  using _read = vi.spyOn(attachment.file, "arrayBuffer").mockReturnValue(buffer.promise);
  const saving = saveVoiceRecording(attachment, environment);
  const reading = readVoiceRecording(attachment, environment);
  const discarding = forgetVoiceRecording(attachment);
  buffer.resolve(bytes.slice().buffer);
  await Promise.all([saving, discarding]);
  expect(await reading).toBeInstanceOf(File);
  expect(await readVoiceRecording(attachment, environment)).toBeNull();
});

it("prunes only unreferenced recordings older than an hour", async () => {
  const old = recording("orphan");
  const boundary = recording("one hour");
  const current = recording("current");
  const now = current.file.lastModified;
  using clock = vi.spyOn(Date, "now").mockReturnValue(now - 3_600_001);
  await saveVoiceRecording(old, environment);
  clock.mockReturnValue(now - 3_600_000);
  await saveVoiceRecording(boundary, environment);
  clock.mockReturnValue(now);
  await saveVoiceRecording(current, environment);
  try {
    expect(await readVoiceRecording(old, environment)).toBeNull();
    expect(await readVoiceRecording(boundary, environment)).toBeInstanceOf(File);
    expect(await readVoiceRecording(current, environment)).toBeInstanceOf(File);
  } finally {
    await forgetVoiceRecording(boundary);
    await forgetVoiceRecording(current);
  }
});

it("keeps a failed read of the original file from blocking a later save", async () => {
  const attachment = recording("retry");
  using _read = vi
    .spyOn(attachment.file, "arrayBuffer")
    .mockRejectedValueOnce(new Error("unreadable"));
  await saveVoiceRecording(attachment, environment);
  expect(await readVoiceRecording(attachment, environment)).toBeNull();
  await saveVoiceRecording(attachment, environment);
  try {
    expect(await readVoiceRecording(attachment, environment)).toBeInstanceOf(File);
  } finally {
    await forgetVoiceRecording(attachment);
  }
});
