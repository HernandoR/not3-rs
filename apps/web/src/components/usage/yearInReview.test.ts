import { WrappedHistory } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { describe, expect, it } from "vite-plus/test";
import { buildYearInReview, REPORT_END, REPORT_START } from "./yearInReview";

const sample: WrappedHistory = {
  models: [{ name: "Public model", family: "codex" }],
  threads: ["one", "two", "no prompts"],
  tasks: [],
  settled: [],
  turns: [],
  prompts: [],
};

const prompt = (at: number, t = 0) => ({ at, t, f: "codex" as const, m: 0 });

describe("local annual report", () => {
  it("decodes the compact Ferrum response without requiring price coverage", () => {
    const wire = {
      ...sample,
      prompts: [{ ...prompt(REPORT_START), phone: 1 }],
      settled: [[0, REPORT_START]],
      turns: [[0, REPORT_START, REPORT_START + 2_000]],
    };
    const read = Schema.decodeUnknownSync(WrappedHistory);
    expect(read(wire)).toEqual(wire);
    expect(() => read({ ...wire, prompts: [prompt(REPORT_START, -1)] })).toThrow();
    expect(() => read({ ...wire, spend: { since: 0, items: [{ t: 0, usd: -2 }] } })).toThrow();
    expect(buildYearInReview(read(wire))).toMatchObject({ count: 1, settled: 1, priced: null });
  });

  it("counts rapid sends per thread and keeps the report range half-open", () => {
    const prompts = [
      prompt(REPORT_START - 1),
      prompt(REPORT_START),
      prompt(REPORT_START + 1_000),
      prompt(REPORT_START + 1_000, 1),
      prompt(REPORT_START + 2_500),
      prompt(REPORT_START + 4_500),
      { ...prompt(REPORT_START + 10_000), untyped: 1 as const },
      prompt(REPORT_START + 15_000, 99),
      { ...prompt(REPORT_END - 1), m: 99 },
      prompt(REPORT_END),
    ];
    const report = buildYearInReview({
      ...sample,
      prompts,
      settled: [
        [0, REPORT_START],
        [0, REPORT_START],
        [2, REPORT_START],
        [1, REPORT_END],
      ],
      tasks: [
        { t: 0, at: REPORT_START },
        { t: 111, at: REPORT_START },
      ],
      spend: {
        since: REPORT_START,
        items: [
          { t: 0, usd: 12.45 },
          { t: 1, usd: 2 },
          { t: 99, usd: 35 },
        ],
      },
    });
    expect(report).toMatchObject({
      count: 4,
      threads: 2,
      activeDays: 2,
      longest: 1,
      tasks: 1,
      settled: 1,
      priced: 14.45,
      topModels: [{ name: "Public model", count: 3 }],
    });
    expect(report?.months[0]).toMatchObject({ prompts: 3, activeDays: 1 });
    expect(report?.months[11]).toMatchObject({ prompts: 1, activeDays: 1 });
  });

  it("groups the early morning with the previous day and handles month boundaries", () => {
    const prompts = [
      new Date(2026, 1, 28, 23),
      new Date(2026, 2, 1, 5, 59),
      new Date(2026, 2, 1, 6),
      new Date(2026, 2, 2, 6),
      new Date(2026, 2, 4, 9),
    ].map((d) => prompt(d.getTime()));
    const report = buildYearInReview({ ...sample, prompts });
    expect(report).toMatchObject({ count: 5, activeDays: 4, longest: 3 });
    expect(report?.months[1]).toMatchObject({ prompts: 2, activeDays: 1 });
    expect(report?.months[2]).toMatchObject({ prompts: 3, activeDays: 3 });
  });

  it("does not manufacture activity from a price, an agent response or a stale reference", () => {
    expect(buildYearInReview(sample)).toBeNull();
    expect(
      buildYearInReview({
        ...sample,
        prompts: [{ ...prompt(REPORT_START), untyped: 1 }, prompt(REPORT_START, 999)],
        spend: { since: REPORT_START, items: [{ t: 1, usd: 5 }] },
      }),
    ).toBeNull();
  });
});

describe("combined annual report", () => {
  const first = new Date(2026, 1, 28, 22).getTime();
  const second = new Date(2026, 2, 1, 7).getTime();
  const third = new Date(2026, 2, 2, 7).getTime();
  const local: WrappedHistory = {
    ...sample,
    models: [{ name: "GPT-6.3-Astra", family: "codex" }],
    threads: ["moved", "local"],
    prompts: [prompt(first), prompt(second, 1), prompt(third)],
    settled: [[0, third]],
    tasks: [
      { t: 0, at: first },
      { t: 0, at: first },
    ],
    spend: { since: first, items: [{ t: 0, m: 0, usd: 4, d: "codex" }] },
  };
  const remote: WrappedHistory = {
    ...sample,
    models: [
      { name: "Claude Opus 5.5 (High)", family: "claude" },
      { name: "GPT-6.3 Astra", family: "codex" },
    ],
    threads: ["remote", "moved"],
    prompts: [
      { ...prompt(first, 1), m: 1 },
      { ...prompt(first + 1_500, 1), m: 1 },
      prompt(second),
      { ...prompt(second + 5_000, 1), m: 1 },
      { ...prompt(third, 1), m: 99 },
    ],
    settled: [
      [1, second],
      [0, second],
    ],
    tasks: [
      { t: 1, at: first },
      { t: 0, at: first },
    ],
    spend: {
      since: first,
      items: [
        { t: 1, m: 1, usd: 6, d: "codex" },
        { t: 1, m: 1, usd: 3, d: "other" },
        { t: 0, m: 0, usd: 2 },
      ],
    },
  };
  it("counts a handoff once and computes daily activity across the sorted union", () => {
    const report = buildYearInReview([local, remote]);
    expect(report).toMatchObject({
      count: 5,
      threads: 3,
      settled: 2,
      activeDays: 3,
      longest: 3,
      tasks: 3,
      priced: 11,
      topModels: [
        { name: "GPT-6.3 Astra", count: 4 },
        { name: "Opus 5.5", count: 1 },
      ],
    });
    expect(report?.months[1]).toMatchObject({ prompts: 1, activeDays: 1 });
    expect(report?.months[2]).toMatchObject({ prompts: 4, activeDays: 2 });
    expect(buildYearInReview([remote, local])).toEqual(report);
    expect(buildYearInReview([remote, local, local, remote])).toEqual(report);
  });

  it("preserves distinct threads on the same day and joins a streak over a month boundary", () => {
    const a = { ...sample, prompts: [prompt(third), prompt(first)] };
    const b = { ...sample, threads: ["other"], prompts: [prompt(second), prompt(third)] };
    expect(buildYearInReview([a, b])).toMatchObject({
      count: 4,
      threads: 2,
      activeDays: 3,
      longest: 3,
      topModels: [{ name: "Public model", count: 4 }],
    });
    expect(buildYearInReview([])).toBeNull();
  });
});
