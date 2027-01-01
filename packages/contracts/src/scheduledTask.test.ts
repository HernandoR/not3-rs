import { describe, expect, it } from "vite-plus/test";
import * as Schema from "effect/Schema";

import {
  ScheduledTask,
  ScheduledTaskListResult,
  ScheduledTaskSchedule,
  ScheduledTaskUpsertInput,
  ScheduledTaskUpsertSchedule,
  reportedScheduledRunStatus,
  scheduledTaskEffectiveSendMode,
} from "./scheduledTask.ts";
const decodeTask = Schema.decodeUnknownSync(ScheduledTask);
const decodeInput = Schema.decodeUnknownSync(ScheduledTaskUpsertInput);
const decodeList = Schema.decodeUnknownSync(ScheduledTaskListResult);
const decodeSchedule = Schema.decodeUnknownSync(ScheduledTaskSchedule);
const decodeUpsertSchedule = Schema.decodeUnknownSync(ScheduledTaskUpsertSchedule);

describe("ScheduledTaskSchedule", () => {
  it("accepts a one-time run only with an offset", () => {
    for (const runAt of ["2026-11-03T09:00Z", "2026-11-03T09:00:00.000-08:00"]) {
      expect(decodeUpsertSchedule({ type: "once", runAt })).toEqual({ type: "once", runAt });
    }
    for (const runAt of [
      "2026-11-03T09:00",
      "2026-13-03T09:00Z",
      "2026-02-30T09:00Z",
      "9999-12-31T23:30-01:00",
      "0000-01-01T00:00+00:01",
      "tomorrow",
    ]) {
      expect(() => decodeUpsertSchedule({ type: "once", runAt })).toThrow();
    }
  });
});

it.each(["literal", "{{body.bad", "{{unknown.field}}"])(
  "rejects invalid dedupe template %s",
  (replayKey) => {
    expect(() => decodeUpsertSchedule({ type: "webhook", dedupe: { replayKey } })).toThrow();
    expect(() =>
      decodeUpsertSchedule({ type: "webhook", dedupe: { coalesceKey: replayKey } }),
    ).toThrow();
  },
);

describe("WebhookFilterPath", () => {
  it.each(["body", "headers.x-event", "body.items[].name", "body.[].id"])(
    "accepts valid filter path %s",
    (path) => {
      expect(decodeUpsertSchedule({ type: "webhook", filters: [{ path, op: "exists" }] })).toEqual({
        type: "webhook",
        filters: [{ path, op: "exists" }],
      });
    },
  );

  it.each(["body.", "body..action", "body.action.", "query.", "body.a. .b", "unknown.action"])(
    "rejects invalid filter path %s on save",
    (path) => {
      expect(() =>
        decodeUpsertSchedule({ type: "webhook", filters: [{ path, op: "exists" }] }),
      ).toThrow();
    },
  );

  it.each(["body..action", "body.action."])("keeps legacy filter path %s readable", (path) => {
    expect(
      decodeSchedule({ type: "webhook", signature: null, filters: [{ path, op: "exists" }] }),
    ).toEqual({
      type: "webhook",
      signature: null,
      filters: [{ path, op: "exists" }],
    });
  });
});

describe("scheduled task compatibility", () => {
  const legacy = {
    id: "task",
    title: "Test",
    prompt: "Review",
    enabled: true,
    projectId: "project",
    schedule: { type: "interval", everyMs: 60000 },
    threadId: "existing",
    workspaceStrategy: { type: "root" },
    modelSelection: { instanceId: "codex", model: "fixture" },
    runtimeMode: "full-access",
    interactionMode: "default",
    createdBy: "agent",
    creationSource: "mcp",
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
    nextRunAt: null,
    lastRunAt: null,
    lastRunStatus: "never",
    lastRunError: null,
    runCount: 0,
  };

  it("retains old rows, defaults delivery to queue and decodes the new metadata", () => {
    const source = { threadId: "origin", environmentId: "linked", title: "Planner" };
    const current = {
      ...legacy,
      id: "new",
      sendMode: "auto",
      gateScript: "git diff --quiet",
      createdFrom: source,
      lastRunStatus: "succeeded",
      lastRunQueued: true,
      lastRunInProgress: true,
    };
    const { tasks } = decodeList({
      tasks: [legacy, current],
    });
    expect(tasks).toHaveLength(2);
    expect(tasks[0]).toMatchObject({ ...legacy, sendMode: "queue" });
    expect(tasks[1]).toMatchObject(current);
    expect(scheduledTaskEffectiveSendMode(tasks[1]!)).toBe("auto");
    expect(scheduledTaskEffectiveSendMode({ ...tasks[1]!, threadMode: "fresh_session" })).toBe(
      "queue",
    );
    expect(scheduledTaskEffectiveSendMode({ ...tasks[1]!, threadId: null })).toBe("queue");
    expect(reportedScheduledRunStatus(tasks[1]!)).toBe("queued");
    expect(reportedScheduledRunStatus({ ...tasks[1]!, lastRunQueued: false })).toBe("running");
    expect(reportedScheduledRunStatus({ ...tasks[1]!, lastRunStatus: "failed" })).toBe("failed");
  });

  it("distinguishes preserving a gate from clearing it and validates edited fields", () => {
    expect(decodeInput(legacy)).not.toHaveProperty("gateScript");
    expect(decodeInput({ ...legacy, gateScript: null })).toHaveProperty("gateScript", null);
    expect(() => decodeInput({ ...legacy, gateScript: " " })).toThrow();
    expect(() => decodeInput({ ...legacy, sendMode: "interrupt" })).toThrow();
    expect(() => decodeTask({ ...legacy, createdFrom: {} })).toThrow();
  });
});
