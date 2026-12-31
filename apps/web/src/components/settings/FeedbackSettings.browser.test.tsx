import { describe, expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";
import { render, stubGlobal } from "../../../test/render";
import { FeedbackSettings } from "./FeedbackSettings";
import { observeFeedbackEvents } from "../../lib/feedback";

describe("Feedback settings", () => {
  it("only hands off the previewed draft after a click and can exclude logs", async () => {
    const openExternal = vi.fn().mockResolvedValue(true);
    using _bridge = stubGlobal("desktopBridge", {
      getClientPlatform: () => "darwin",
      feedbackLog: async () => ["12:34:56Z WARN database busy", "token=SECRET"],
      openExternal,
    });
    await using screen = await render(<FeedbackSettings />);
    const anchor = screen.container.querySelector("a")!;
    const preview = screen.container.querySelector("pre")!;
    expect(screen.container.textContent).toContain("browser history");
    expect(screen.container.textContent).toContain("only when you submit it");
    await expect.poll(() => preview.textContent).toContain("12:34:56Z WARN database busy");
    expect(anchor.href).not.toContain("SECRET");
    expect(new URL(anchor.href).searchParams.get("body")).toBe(preview.textContent);
    expect(openExternal).not.toHaveBeenCalled();
    await userEvent.click(anchor);
    expect(openExternal).toHaveBeenCalledExactlyOnceWith(anchor.href);
    await userEvent.click(page.getByRole("checkbox"));
    expect(new URL(anchor.href).searchParams.get("body")).not.toContain("database busy");
    expect(preview.textContent).not.toContain("Session log");
    expect(openExternal).toHaveBeenCalledTimes(1);
  });

  it("does not open an incomplete draft or add a late log after the user opts out", async () => {
    const logs = Promise.withResolvers<string[]>();
    const openExternal = vi.fn().mockResolvedValue(true);
    using _bridge = stubGlobal("desktopBridge", {
      getClientPlatform: () => "darwin",
      feedbackLog: () => logs.promise,
      openExternal,
    });
    await using screen = await render(<FeedbackSettings />);
    const anchor = screen.container.querySelector("a")!;
    expect(anchor.hasAttribute("href")).toBe(false);
    anchor.click();
    expect(openExternal).not.toHaveBeenCalled();
    await userEvent.click(page.getByRole("checkbox"));
    expect(new URL(anchor.href).searchParams.get("body")).not.toContain("Session log");
    logs.resolve(["12:34:56Z WARN database busy"]);
    await userEvent.click(anchor);
    expect(openExternal).toHaveBeenCalledExactlyOnceWith(anchor.href);
    expect(new URL(anchor.href).searchParams.get("body")).not.toContain("database busy");
    page.getByRole("checkbox").element().focus();
    await userEvent.keyboard(" ");
    await expect
      .poll(() => new URL(anchor.href).searchParams.get("body"))
      .toContain("database busy");
  });

  it("keeps web errors categorical and renders an ordinary browser link", async () => {
    using _bridge = stubGlobal("desktopBridge", undefined);
    const stop = observeFeedbackEvents();
    try {
      window.dispatchEvent(new ErrorEvent("error", { message: "file:///private/SECRET" }));
    } finally {
      stop();
    }
    await using screen = await render(<FeedbackSettings />);
    const anchor = screen.container.querySelector("a")!;
    await expect
      .poll(() => new URL(anchor.href).searchParams.get("body"))
      .toContain("ERROR client error");
    expect(anchor.target).toBe("_blank");
    expect(anchor.rel).toContain("noreferrer");
    expect(anchor.href).not.toContain("SECRET");
  });
});
