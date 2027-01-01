import { describe, expect, it, vi } from "vite-plus/test";

import { stubGlobal } from "../../test/render";
import { showBootError } from "./bootError";

const failure = "SYNTHETIC_PRIVATE_EXCEPTION";
const event = "02:11:03Z WARN database busy";

function mountBootFailure(error = new Error(failure)) {
  const shell = document.createElement("div");
  shell.id = "boot-shell";
  document.body.append(shell);
  using _storage = stubGlobal("sessionStorage", { getItem: () => null, setItem: () => {} });
  using _console = vi.spyOn(console, "error").mockImplementation(() => {});
  showBootError(error);
  const link = shell.querySelector<HTMLAnchorElement>("#boot-error-report a")!;
  expect(shell.querySelector("#boot-error-details")?.textContent).toContain(failure);
  expect(link.textContent).toBe("Open issue draft on GitHub");
  // Observe whether the desktop handler claimed this click, then cancel any
  // browser fallback so the test never navigates, even if the handler breaks.
  const click = () => {
    let claimed = false;
    shell.addEventListener(
      "click",
      (e) => {
        claimed = e.defaultPrevented;
        e.preventDefault();
      },
      { once: true },
    );
    link.click();
    return claimed;
  };
  return {
    shell,
    link,
    click,
    logged: _console.mock.calls.slice(),
    [Symbol.dispose]: () => shell.remove(),
  };
}

function draftBody(link: HTMLAnchorElement) {
  const url = new URL(link.href);
  expect(url.origin + url.pathname).toBe("https://github.com/HernandoR/not3-rs/issues/new");
  expect([...url.searchParams.keys()].sort()).toEqual(["body", "title"]);
  expect(url.searchParams.get("title")).toBe("Not3 Code failed to start");
  const body = url.searchParams.get("body")!;
  expect(body).toContain("ERROR startup failed");
  expect(body).not.toContain(failure);
  expect(link.href).not.toContain(failure);
  return body;
}

describe("startup failure feedback before React mounts", () => {
  it("copies and logs only the scrubbed local report, separate from the GitHub link", () => {
    using _bridge = stubGlobal("desktopBridge", undefined);
    using write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    const error = new Error(failure + "\nAuthorization: Bearer SECRET", {
      cause: new Error("client_secret=SECRET"),
    });
    error.stack = "    at start (https://name:SECRET@private.test/start.js?token=SECRET:22:9)";
    using boot = mountBootFailure(error);
    const report = boot.shell.querySelector("#boot-error-details")!.textContent!;
    expect(report).toContain("at start (/start.js:22:9)");
    expect(report).not.toContain("SECRET");
    expect(report).not.toContain("private.test");
    expect(boot.logged).toEqual([["Not3 Code failed to start.", report]]);
    expect(boot.shell.textContent).toContain("Details may include local file paths and names.");
    // The disclosure should be visible with the issue link even if the preview is collapsed.
    expect(boot.shell.textContent).toContain("browser history");
    expect(boot.shell.textContent).toContain("only when you submit it");
    expect(boot.shell.querySelector("#boot-error-draft")!.textContent).not.toContain(
      "browser history",
    );
    boot.shell.querySelector<HTMLButtonElement>("#boot-error-report button")!.click();
    expect(write).toHaveBeenCalledExactlyOnceWith(report);
    expect(draftBody(boot.link)).not.toContain("start.js");
    expect(boot.link.href).not.toContain("SECRET");
  });

  it.each(["success", "failure"])(
    "opens a draft only on a click before and after log read %s",
    async (result) => {
      const logs = Promise.withResolvers<string[]>();
      const openExternal = vi.fn().mockResolvedValue(true);
      using _bridge = stubGlobal("desktopBridge", {
        getClientPlatform: () => "darwin",
        getUpdateState: async () => ({ status: "idle" }),
        onUpdateState: () => () => {},
        feedbackLog: () => logs.promise,
        openExternal,
      });
      using open = vi.spyOn(window, "open").mockReturnValue(null);
      using fetch = vi.spyOn(window, "fetch").mockResolvedValue(new Response());
      using boot = mountBootFailure();
      expect(draftBody(boot.link)).not.toContain(event);
      expect(openExternal).not.toHaveBeenCalled();
      expect(boot.click()).toBe(true);
      expect(openExternal).toHaveBeenCalledExactlyOnceWith(boot.link.href);

      if (result === "success") {
        logs.resolve([event, "02:11:03Z WARN provider " + failure]);
        await expect.poll(() => draftBody(boot.link)).toContain(event);
      } else {
        logs.reject(new Error(failure));
        await logs.promise.catch(() => {});
        expect(draftBody(boot.link)).not.toContain(event);
      }
      expect(openExternal).toHaveBeenCalledTimes(1);
      expect(boot.click()).toBe(true);
      expect(openExternal).toHaveBeenCalledTimes(2);
      expect(openExternal).toHaveBeenLastCalledWith(boot.link.href);
      expect(open).not.toHaveBeenCalled();
      expect(fetch).not.toHaveBeenCalled();
    },
  );

  it("keeps the preview and link in sync when logs arrive after opting out", async () => {
    const logs = Promise.withResolvers<string[]>();
    const openExternal = vi.fn().mockResolvedValue(true);
    using _bridge = stubGlobal("desktopBridge", {
      getClientPlatform: () => "darwin",
      getUpdateState: async () => ({ status: "idle" }),
      onUpdateState: () => () => {},
      feedbackLog: () => logs.promise,
      openExternal,
    });
    using boot = mountBootFailure();
    const checkbox = boot.shell.querySelector<HTMLInputElement>("input[type=checkbox]")!;
    const preview = boot.shell.querySelector("#boot-error-preview")!;
    expect(preview.textContent).toBe(draftBody(boot.link));
    checkbox.click();
    const without = boot.link.href;
    expect(new URL(without).searchParams.get("body")).toBe(preview.textContent);
    expect(preview.textContent).not.toContain("Session log");
    logs.resolve([event, failure]);
    await expect.poll(() => preview.hasAttribute("aria-busy")).toBe(false);
    expect(boot.link.href).toBe(without);
    expect(openExternal).not.toHaveBeenCalled();
    boot.click();
    expect(openExternal).toHaveBeenCalledExactlyOnceWith(without);
    checkbox.click();
    expect(preview.textContent).toBe(draftBody(boot.link));
    expect(preview.textContent).toContain(event);
  });

  it("keeps a browser draft link when the desktop bridge has not started", () => {
    using _bridge = stubGlobal("desktopBridge", undefined);
    using open = vi.spyOn(window, "open").mockReturnValue(null);
    using fetch = vi.spyOn(window, "fetch").mockResolvedValue(new Response());
    using boot = mountBootFailure();
    expect(draftBody(boot.link)).toContain("(web)");
    expect(boot.link.target).toBe("_blank");
    expect(boot.link.relList.contains("noreferrer")).toBe(true);
    expect(boot.click()).toBe(false);
    expect(open).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });
});
