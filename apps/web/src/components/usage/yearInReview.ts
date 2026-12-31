import type { WrappedHistory } from "@t3tools/contracts";

// These are the bounds of server.getWrappedHistory. The final UTC day is inclusive.
export const REPORT_START = Date.UTC(2026, 0, 1);
export const REPORT_END = Date.UTC(2026, 11, 22);
const DAY = 86_400_000;
const SIX_HOURS = 6 * 60 * 60 * 1_000;
const inRange = (at: number) => at >= REPORT_START && at < REPORT_END;

/** The review counts late-night activity with the preceding local day. Work in
 * calendar days so daylight-saving changes cannot break an otherwise continuous streak. */
function localDay(at: number): number {
  const offset = new Date(at).getTimezoneOffset() * 60_000;
  const day = Math.floor((at - offset - SIX_HOURS) / DAY);
  return Math.max(day, REPORT_START / DAY);
}

// Older servers use several spellings of the same public model. Resolve indices
// against each machine's own table before comparing model names or prices.
function modelName({ name }: WrappedHistory["models"][number]) {
  return name
    .replace(/^Claude /u, "")
    .replace(/ \((?:Minimal|Low|Medium|High|Max)\)$/u, "")
    .replace(/^Gemini Neon$/u, "Gemini 4 Neon")
    .replace(
      /^(GPT-[\d.]+)((?:-[A-Z][a-z]+)+)$/u,
      (_, version: string, rest: string) => version + rest.replaceAll("-", " "),
    );
}

export function buildYearInReview(input: WrappedHistory | readonly WrappedHistory[]) {
  const histories = "prompts" in input ? [input] : input;
  const prompts: { thread: string; at: number; name: string | undefined }[] = [];
  const settled = new Set<string>();
  const tasks = new Map<string, number>();
  const prices = new Map<string, number>();
  for (const history of histories) {
    const models = history.models.map(modelName);
    for (const { t, at, m, untyped } of history.prompts) {
      const thread = history.threads[t];
      if (untyped || !thread || !inRange(at)) continue;
      prompts.push({ thread, at, name: m === undefined ? undefined : models[m] });
    }
    for (const [t, at] of history.settled) {
      const thread = history.threads[t];
      if (thread && inRange(at)) settled.add(thread);
    }
    // Two simultaneous tasks on one machine are distinct. Other machines can
    // carry copies of either or both after a handoff, in either arrival order.
    const own = new Map<string, number>();
    for (const { t, at } of history.tasks) {
      const thread = history.threads[t];
      if (!thread || !inRange(at)) continue;
      const key = JSON.stringify([thread, at]);
      const count = (own.get(key) ?? 0) + 1;
      own.set(key, count);
      tasks.set(key, Math.max(tasks.get(key) ?? 0, count));
    }
    for (const { t, m, d, usd } of history.spend?.items ?? []) {
      const thread = history.threads[t];
      if (!thread) continue;
      const key = JSON.stringify([thread, m === undefined ? "" : (models[m] ?? ""), d ?? ""]);
      prices.set(key, Math.max(prices.get(key) ?? 0, usd));
    }
  }
  if (!prompts.length) return null;
  // Identical thread/time pairs collapse with rapid sends below. Prefer a
  // known model when a copied prompt lacks its model in one of the histories.
  prompts.sort((a, b) => a.at - b.at || Number(!!b.name) - Number(!!a.name));
  const months = Array.from({ length: 12 }, (_, month) => ({
    start: Date.UTC(2026, month, 1),
    prompts: 0,
    activeDays: 0,
  }));
  const active = new Set<number>();
  const last = new Map<string, number>();
  const byModel = new Map<string, number>();
  let total = 0;
  let longest = 0;
  let streak = 0;
  let previousDay = -1;
  for (const { thread, at, name } of prompts) {
    const previous = last.get(thread);
    last.set(thread, at);
    if (previous !== undefined && at - previous < 2_000) continue;
    const day = localDay(at);
    const month = months[new Date(day * DAY).getUTCMonth()]!;
    total++;
    month.prompts++;
    if (!active.has(day)) {
      active.add(day);
      month.activeDays++;
      streak = previousDay === day - 1 ? streak + 1 : 1;
      previousDay = day;
      longest = Math.max(longest, streak);
    }
    if (name) byModel.set(name, (byModel.get(name) ?? 0) + 1);
  }
  let priced = 0;
  for (const usd of prices.values()) priced += usd;
  return {
    count: total,
    threads: last.size,
    settled: Array.from(settled).filter((id) => last.has(id)).length,
    activeDays: active.size,
    longest,
    tasks: Array.from(tasks.values()).reduce((sum, count) => sum + count, 0),
    months,
    topModels: Array.from(byModel, ([name, count]) => ({ name, count }))
      .sort((a, b) => b.count - a.count || a.name.localeCompare(b.name))
      .slice(0, 4),
    priced: Number.isFinite(priced) && priced > 0 ? priced : null,
  };
}

export type YearInReviewReport = NonNullable<ReturnType<typeof buildYearInReview>>;
