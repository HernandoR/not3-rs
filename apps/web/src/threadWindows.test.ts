import { EnvironmentId, ThreadId, type ScopedThreadRef } from "@t3tools/contracts";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";

import { createMemoryStorage, threadWindowStorage } from "./lib/storage";
import { showThreadWindow, startThreadWindowTracking, threadWindowAction } from "./threadWindows";

const state = vi.hoisted(() => ({
  flush: vi.fn(),
  restore: vi.fn(),
  toast: vi.fn(),
  unpersisted: vi.fn(),
  preparing: vi.fn(() => 0),
}));

vi.mock("./components/chat/preparingComposerImages", () => ({
  countPreparingComposerImages: state.preparing,
}));
vi.mock("./composerDraftStore", () => ({
  flushWindowComposerDrafts: state.flush,
  hasUnpersistedWindowAttachments: state.unpersisted,
  restoreWindowComposerDraft: state.restore,
}));
vi.mock("./components/ui/toast", () => ({ toastManager: { add: state.toast } }));

const local = { environmentId: EnvironmentId.make("local"), threadId: ThreadId.make("same-id") };
const remote = { ...local, environmentId: EnvironmentId.make("remote") };

function setup(own: ScopedThreadRef | null, open: readonly ScopedThreadRef[]) {
  const show = vi.fn(async (_thread: ScopedThreadRef, _detached: boolean) => {});
  const remove = vi.fn();
  const onChange = vi.fn((_listener: (refs: readonly ScopedThreadRef[]) => void) => remove);
  const bridge = {
    getThreadWindow: () => own,
    getOpenThreadWindows: () => open,
    showThreadWindow: show,
    onThreadWindowsChange: onChange,
  };
  const localStorage = createMemoryStorage();
  const sessionStorage = createMemoryStorage();
  vi.stubGlobal("window", { desktopBridge: bridge, localStorage, sessionStorage });
  return { show, onChange, remove, localStorage, sessionStorage };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("thread windows", () => {
  it("keeps the current editor while attachments are being prepared or still live only there", async () => {
    const { show } = setup(null, []);
    state.preparing.mockReturnValueOnce(1);
    await showThreadWindow(local, true);
    state.unpersisted.mockReturnValueOnce(true);
    await showThreadWindow(local, true);
    expect(state.toast).toHaveBeenCalledTimes(2);
    expect(show).not.toHaveBeenCalled();
  });

  it("hides the experiment in browsers and keeps a return action after disabling the preference", async () => {
    vi.stubGlobal("window", {});
    expect(threadWindowAction(local, true)).toBeUndefined();
    const { show } = setup(null, [remote]);
    expect(threadWindowAction(local, false)).toBeUndefined();
    expect(threadWindowAction(local, true)).toBe("open");
    expect(threadWindowAction(remote, false)).toBe("return");
    await showThreadWindow(local, true);
    expect(show).toHaveBeenCalledWith(local, true);
    expect(state.flush.mock.invocationCallOrder[0]!).toBeLessThan(
      show.mock.invocationCallOrder[0]!,
    );
  });

  it("returns only the detached window's own thread, and never registers main-window listeners there", async () => {
    const { show, onChange } = setup(remote, [remote]);
    expect(threadWindowAction(local, true)).toBeUndefined();
    expect(threadWindowAction(remote, false)).toBe("return");
    startThreadWindowTracking()();
    expect(onChange).not.toHaveBeenCalled();
    await showThreadWindow(remote, false);
    expect(show).toHaveBeenCalledWith(remote, false);
  });

  it("restores only a closed window's draft when ids coincide across machines", () => {
    const { onChange, remove } = setup(null, [local, remote]);
    const dispose = startThreadWindowTracking();
    const notify = onChange.mock.calls[0]![0];
    notify([local]);
    notify([local]);
    expect(state.restore.mock.calls).toEqual([[remote]]);
    notify([]);
    expect(state.restore.mock.calls).toEqual([[remote], [local]]);
    dispose();
    expect(remove).toHaveBeenCalledOnce();
  });

  it("can start with the main layout without overwriting its terminal or panel state", () => {
    const { localStorage, sessionStorage } = setup(remote, [remote]);
    localStorage.setItem("panels", "main");
    const layout = threadWindowStorage();
    expect(layout.getItem("panels")).toBe("main");
    layout.setItem("panels", "child");
    expect(sessionStorage.getItem("panels")).toBe("child");
    expect(localStorage.getItem("panels")).toBe("main");
  });

  it("reports failures without handing off when the existing draft could not be saved", async () => {
    const { show } = setup(null, []);
    state.flush.mockImplementationOnce(() => {
      throw new Error("no storage");
    });
    await showThreadWindow(local, true);
    expect(state.toast).toHaveBeenCalledWith(expect.objectContaining({ type: "error" }));
    expect(show).not.toHaveBeenCalled();
  });
});
