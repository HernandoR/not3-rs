import { describe, expect, it, vi } from "vite-plus/test";
import type { DesktopBridge } from "@t3tools/contracts";
import { buildFeedbackDraft, readFeedbackLog } from "./feedback";

const environment = { version: "0.2.4-beta.2", surface: "desktop", platform: "darwin" };
const event = "02:11:03Z WARN database busy";

describe("GitHub feedback link", () => {
  it("targets the repository's new issue page and prefills exactly the preview", () => {
    const draft = buildFeedbackDraft(environment, [event]);
    const url = new URL(draft.href);
    expect(url.origin + url.pathname).toBe("https://github.com/HernandoR/not3-rs/issues/new");
    expect([...url.searchParams.keys()]).toEqual(["body"]);
    expect(url.searchParams.get("body")).toBe(draft.body);
    expect(draft.body).toContain("Not3 Code 0.2.4-beta.2 (desktop)");
    expect(draft.body).toContain("macOS");
    expect(draft.body).toContain(event);
    expect(draft.body).toContain("Steps to reproduce");
  });

  it("keeps arbitrary text and credentials out of the URL, even from a faulty bridge", () => {
    const draft = buildFeedbackDraft(
      { version: "0.1.2\nSECRET", platform: "Win32 SECRET", surface: "SECRET" },
      [
        "http://SECRET.local?token=SECRET",
        "02:11:03Z WARN server /Users/SECRET",
        "02:11:03Z ERROR Authorization: Bearer SECRET",
        "02:11:03Z WARN server\nSECRET",
        "02:11:03Z WARN server&labels=SECRET",
        "28:91:01Z WARN desktop",
        event,
      ],
    );
    expect(draft.href).not.toContain("SECRET");
    expect(draft.body).toContain("unknown (web)");
    expect(draft.body).toContain("Windows");
    expect(draft.body).not.toContain("28:91");
    expect(draft.body).toContain(event);
  });

  it("retains the newest complete events within a bounded, valid URL", () => {
    const draft = buildFeedbackDraft(environment, [
      event,
      ...Array.from({ length: 200 }, () => "12:34:56Z ERROR database migration"),
      "23:59:59Z ERROR server failed",
    ]);
    expect(draft.href.length).toBeLessThanOrEqual(1900);
    expect(new URL(draft.href).searchParams.get("body")).toBe(draft.body);
    expect(draft.body).not.toContain(event);
    expect(draft.body).toContain("23:59:59Z ERROR server failed");
    expect(draft.body.endsWith("```")).toBe(true);
  });

  it("reserves the last log entry for the startup failure", () => {
    const lines = Array.from(
      { length: 32 },
      (_, i) => `10:00:${String(i).padStart(2, "0")}Z WARN MCP`,
    );
    const { body } = buildFeedbackDraft(environment, lines, true);
    expect(body).not.toContain("10:00:00Z WARN MCP");
    expect(body).toContain("10:00:01Z WARN MCP");
    expect(body.match(/^\d{2}:\d{2}:\d{2}Z /gm)).toHaveLength(32);
    expect(body).toContain("ERROR startup failed");
  });

  it("still produces a report when the native log request never returns", async () => {
    vi.useFakeTimers();
    try {
      const bridge = { feedbackLog: () => new Promise(() => {}) } as unknown as DesktopBridge;
      const log = readFeedbackLog(bridge);
      await vi.advanceTimersByTimeAsync(1_500);
      expect(await log).toEqual([]);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("orders session events across midnight and ignores unrecognized lines", async () => {
    const bridge = {
      feedbackLog: async () => ["00:00:01Z WARN provider", "unexpected", "23:59:50Z ERROR server"],
    } as unknown as DesktopBridge;
    using _clock = vi.spyOn(Date, "now").mockReturnValue(Date.parse("2026-12-31T00:00:02Z"));
    expect(await readFeedbackLog(bridge)).toEqual([
      "23:59:50Z ERROR server",
      "00:00:01Z WARN provider",
    ]);
  });

  it("supports an empty report, an older bridge and a failed log read", async () => {
    const broken = {
      feedbackLog: () => Promise.reject(new Error("SECRET")),
    } as unknown as DesktopBridge;
    const events = await readFeedbackLog(broken);
    expect(events).toEqual(await readFeedbackLog(undefined));
    expect(buildFeedbackDraft(environment, events).body).not.toContain("Session log");
    const boot = buildFeedbackDraft(environment, events, true);
    expect(boot.body).toContain("ERROR startup failed");
    expect(boot.href).not.toContain("SECRET");
    expect(new URL(boot.href).searchParams.get("title")).toBe("Not3 Code failed to start");
  });
});
