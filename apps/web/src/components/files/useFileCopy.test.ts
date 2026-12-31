import { EnvironmentId } from "@t3tools/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";

import { readClipboardFile } from "./clipboardFile";
import { copyFileToClipboard, useFileCopy } from "./useFileCopy";

const state = vi.hoisted(() => ({
  read: vi.fn(() => true),
  connection: vi.fn(() => ({ httpBaseUrl: "https://build.example:1234/" })),
  fileUrl: vi.fn<() => null | (() => Promise<string>)>(() => null),
  add: vi.fn(() => "progress"),
  close: vi.fn(),
  native: vi.fn(async () => "copied"),
  fetch: vi.fn<typeof fetch>(),
}));

vi.mock("~/state/session", () => ({
  readEnvironmentScope: state.read,
  readPreparedConnection: state.connection,
}));
vi.mock("~/state/primaryEnvironment", () => ({ readHostEnvironmentId: () => "local" }));
vi.mock("../ui/toast", () => ({ toastManager: { add: state.add, close: state.close } }));
vi.mock("./useFileUrl", () => ({ useFileUrl: state.fileUrl }));

const environment = EnvironmentId.make("remote");
const base = "https://build.example:1234";
const path = "/api/assets/eyJwYXRoIjoiYSJ9.sig_3-4/photo.jpg";
const source = async () => ({ url: base + path, name: "photo.jpg" });
const binary = () => new Response(Uint8Array.of(0, 255));

beforeEach(() => {
  vi.stubGlobal("fetch", state.fetch);
  vi.stubGlobal("window", { desktopBridge: { copyFile: state.native } });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.useRealTimers();
});

describe("copying files to the system clipboard", () => {
  it("does not offer copying outside desktop or without filesystem read access", () => {
    expect(useFileCopy(environment)).toBeNull();
    state.fileUrl.mockReturnValueOnce(async () => base + path);
    vi.stubGlobal("window", {});
    expect(useFileCopy(environment)).toBeNull();
    state.read.mockReturnValueOnce(false);
    return expect(
      readClipboardFile(environment, base + path, new AbortController().signal),
    ).rejects.toMatchObject({ reason: "permission" });
  });

  it("copies bytes from the current machine and never sends a path or URL to the shell", async () => {
    state.fetch.mockResolvedValueOnce(binary());
    await copyFileToClipboard(environment, source);
    expect(state.fetch).toHaveBeenCalledWith(new URL(base + path), {
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: "error",
      cache: "no-store",
      signal: expect.any(AbortSignal),
    });
    expect(state.native.mock.calls).toEqual([[{ data: Uint8Array.of(0, 255), name: "photo.jpg" }]]);
    expect(state.add).toHaveBeenLastCalledWith(
      expect.objectContaining({ type: "success", description: "photo.jpg" }),
    );
  });

  it.each([
    "https://evil.example" + path,
    "http://build.example:1234" + path,
    "https://build.example" + path,
    "https://user:token@build.example:1234" + path,
    "file:///etc/hosts",
    base + "/api/assets/no-token/file",
    base + "/api/assets/from.token/dir%2Ffile",
    base + "/api/assets/from.token/dir%5Cfile",
    base + "/api/assets/from.token/dir/file",
    base + "/api/server/logs",
    base + path + "?redirect=1",
    base + path + "#test",
  ])("refuses unsigned, untrusted or malformed URLs (%s)", async (url) => {
    await copyFileToClipboard(environment, async () => ({ url, name: "file" }));
    expect(state.fetch).not.toHaveBeenCalled();
    expect(state.native).not.toHaveBeenCalled();
    expect(state.add).toHaveBeenLastCalledWith(expect.objectContaining({ type: "error" }));
    expect(JSON.stringify(state.add.mock.calls)).not.toContain(url);
  });

  it("rejects revoked permission or an environment change while streaming", async () => {
    state.fetch.mockResolvedValueOnce(binary()).mockResolvedValueOnce(binary());
    state.read.mockReturnValueOnce(true).mockReturnValueOnce(false);
    await copyFileToClipboard(environment, source);
    expect(state.add).toHaveBeenLastCalledWith(
      expect.objectContaining({
        type: "error",
        description: "This connection cannot read host files.",
      }),
    );
    state.connection
      .mockReturnValueOnce({ httpBaseUrl: base })
      .mockReturnValueOnce({ httpBaseUrl: "https://other.example/" });
    await copyFileToClipboard(environment, source);
    expect(state.native).not.toHaveBeenCalled();
  });

  it("refuses a web page, redirect, denied request or partial response", async () => {
    for (const response of [
      new Response("<html>", { headers: { "content-type": "text/html; charset=utf-8" } }),
      new Response("", { status: 302 }),
      new Response("", { status: 403 }),
      new Response("", { status: 206 }),
    ]) {
      state.fetch.mockResolvedValueOnce(response);
      await copyFileToClipboard(environment, source);
      expect(state.add).toHaveBeenLastCalledWith(expect.objectContaining({ type: "error" }));
    }
    expect(state.native).not.toHaveBeenCalled();
  });

  it("caps both declared size and actual streamed bytes", async () => {
    state.fetch.mockResolvedValueOnce(
      new Response("x", { headers: { "content-length": "33554433" } }),
    );
    await copyFileToClipboard(environment, source);
    expect(state.add).toHaveBeenLastCalledWith(
      expect.objectContaining({ type: "error", description: "You can copy files up to 32 MiB." }),
    );
    const cancelled = vi.fn();
    state.fetch.mockResolvedValueOnce(
      new Response(
        new ReadableStream({
          pull(controller) {
            controller.enqueue(Uint8Array.of(1, 2));
          },
          cancel: cancelled,
        }),
      ),
    );
    await expect(
      readClipboardFile(environment, base + path, new AbortController().signal, 3),
    ).rejects.toMatchObject({ reason: "too-large" });
    expect(cancelled).toHaveBeenCalledOnce();
    expect(state.native).not.toHaveBeenCalled();
  });

  it("supersedes a slow grant and does not leak its signed URL in failures", async () => {
    state.fetch.mockResolvedValueOnce(binary());
    const first = copyFileToClipboard(environment, () => new Promise(() => {}));
    await copyFileToClipboard(environment, source);
    await first;
    expect(state.native).toHaveBeenCalledOnce();
    expect(state.close).toHaveBeenCalledWith("progress");
    state.fetch.mockRejectedValueOnce(new Error("Unable to load " + base + path));
    await copyFileToClipboard(environment, source);
    expect(JSON.stringify(state.add.mock.calls)).not.toContain(path);
  });

  it("times out grant resolution and reports native write failures", async () => {
    vi.useFakeTimers();
    const pending = copyFileToClipboard(environment, () => new Promise(() => {}));
    await vi.advanceTimersByTimeAsync(60_000);
    await pending;
    expect(state.add).toHaveBeenLastCalledWith(expect.objectContaining({ type: "error" }));
    state.fetch.mockResolvedValueOnce(binary());
    state.native.mockResolvedValueOnce("write-failed");
    await copyFileToClipboard(environment, source);
    expect(state.add).toHaveBeenLastCalledWith(
      expect.objectContaining({
        type: "error",
        description: expect.stringContaining("disk space"),
      }),
    );
  });
});
