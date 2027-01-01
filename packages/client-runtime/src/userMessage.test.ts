import { describe, expect, it } from "vite-plus/test";

import { ComposerContextId, GuestMessageId } from "@t3tools/contracts";

import {
  fileQuotePreview,
  splitUserMessageFileQuotes,
  resolveUserMessageFileCards,
  resolveUserMessagePresentation,
} from "./userMessage.ts";

describe("resolveUserMessageFileCards", () => {
  const file = {
    type: "file" as const,
    id: "report",
    name: "report.pdf",
    mimeType: "application/pdf",
    sizeBytes: 1024,
  };
  const record = {
    ...file,
    version: 1 as const,
    kind: "file" as const,
    contextId: ComposerContextId.make("report"),
    label: file.name,
    attachmentId: file.id,
  };
  const context = { version: 1 as const, records: [record] };
  const reference = "[report.pdf](t3-context://v1/file/report)";

  it("shows file cards for bare attachments and bound file references", () => {
    for (const text of ["", " \n", reference]) {
      expect(resolveUserMessageFileCards({ text, attachments: [file], context })).toEqual([file]);
    }
    expect(
      resolveUserMessageFileCards({
        text: `${reference}\n${reference}`,
        attachments: [file],
        context,
      }),
    ).toEqual([file]);
  });

  it("keeps words and unavailable or non-file references in the bubble", () => {
    for (const text of [
      `read ${reference}`,
      "[missing.pdf](t3-context://v1/file/missing)",
      "[report.pdf](t3-context://v1/mention/report)",
    ]) {
      expect(resolveUserMessageFileCards({ text, attachments: [file], context })).toBeNull();
    }
    expect(resolveUserMessageFileCards({ text: reference, attachments: [file] })).toBeNull();
    expect(
      resolveUserMessageFileCards({
        text: reference,
        attachments: [file],
        context: {
          version: 1,
          records: [
            {
              version: 1,
              kind: "file",
              contextId: record.contextId,
              label: file.name,
              payload: {},
            },
          ],
        },
      }),
    ).toBeNull();
    expect(
      resolveUserMessageFileCards({
        text: reference,
        attachments: [{ ...file, id: "other" }],
        context,
      }),
    ).toBeNull();
  });
});

describe("resolveUserMessagePresentation", () => {
  it("shows a guest's own words and name, not the attributed text the agent reads", () => {
    expect(
      resolveUserMessagePresentation({
        role: "user",
        createdBy: "user",
        text: "Message from guest Sam, sent by the owner:\n\nWhy?",
        context: {
          guest: {
            guestMessageId: GuestMessageId.make("guest-message:one"),
            name: "Sam",
            text: "Why?",
          },
        },
      }),
    ).toEqual({ text: "Why?", attribution: "guest", scheduledTaskId: undefined, guestName: "Sam" });
  });
});

describe("file quote cards", () => {
  const record = {
    version: 1 as const,
    kind: "review-comment" as const,
    contextId: ComposerContextId.make("excerpt"),
    label: "src/app.ts:42-44",
    sectionId: "file:src/app.ts",
    sectionTitle: "File excerpt",
    filePath: "src/app.ts",
    startIndex: 0,
    endIndex: 2,
    rangeLabel: "L42 to L44",
    text: "",
    diff: "first\r\n  second\r\nthird",
    fenceLanguage: "ts",
  };
  const reference = "[src/app.ts:42-44](t3-context://v1/review-comment/excerpt)";

  it("moves only bound, uncommented file references out of the text", () => {
    const source = `See ${reference} here.`;
    expect(splitUserMessageFileQuotes(source, [record])).toEqual({
      text: "See here.",
      quotes: [{ record, start: 4 }],
    });
    for (const records of [
      [],
      [{ ...record, text: "please review" }],
      [{ ...record, sectionId: "diff:1" }],
    ]) {
      expect(splitUserMessageFileQuotes(source, records)).toEqual({ text: source, quotes: [] });
    }
    const fenced = ["```", reference, "```"].join("\n");
    expect(splitUserMessageFileQuotes(fenced, [record])).toEqual({ text: fenced, quotes: [] });
  });

  it("shows two lines using absolute line numbers and skips highlighting very long lines", () => {
    expect(fileQuotePreview(record)).toEqual({
      lines: [
        { number: 42, text: "first" },
        { number: 43, text: "  second" },
      ],
      code: "first\n  second",
    });
    const diff = "a".repeat(1001);
    expect(fileQuotePreview({ ...record, diff, rangeLabel: "", startIndex: 3 })).toEqual({
      lines: [{ number: 4, text: diff }],
      code: null,
    });
  });
});
