import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { shouldRetry } from "./retry-runner-failures.ts";

const run = {
  id: 42,
  workflow_id: 7,
  run_attempt: 1,
  path: ".github/workflows/release.yml",
  status: "completed",
  conclusion: "failure",
};
const cancelled = { id: 10, conclusion: "cancelled", runner_id: 0, steps: [] };
const allocation = "The job was not acquired by Runner of type hosted even after multiple attempts";
const warning =
  "Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.";

function check({
  event = run,
  latest = event,
  jobs = [cancelled] as unknown[],
  total = jobs.length,
  messages = [allocation, warning],
} = {}) {
  return shouldRetry(event, (path) => {
    switch (path) {
      case `actions/runs/42/attempts/${event.run_attempt}/jobs?per_page=100`:
        return { jobs, total_count: total };
      case "check-runs/10/annotations?per_page=100":
      case "check-runs/11/annotations?per_page=100":
        return messages.map((message) => ({ message }));
      case "actions/workflows/7/runs?per_page=1":
        return { workflow_runs: [latest] };
      default:
        NodeAssert.fail(path);
    }
  });
}

NodeTest.it("retries both unassigned Mac jobs and lets GitHub resume skipped dependents", () => {
  NodeAssert.ok(
    check({
      jobs: [
        cancelled,
        { ...cancelled, id: 11 },
        { conclusion: "success" },
        { conclusion: "skipped" },
      ],
    }),
  );
  NodeAssert.ok(
    check({ event: { ...run, path: ".github/workflows/release-cache.yml", run_attempt: 3 } }),
  );
  NodeAssert.ok(check({ jobs: [{ ...cancelled, conclusion: "failure", runner_id: null }] }));
});

NodeTest.it("a capacity warning alone cannot turn a cancellation into a retry", () => {
  NodeAssert.ok(
    !check({ messages: ["Canceling since a higher priority waiting request exists", warning] }),
  );
  NodeAssert.ok(!check({ messages: [] }));
  NodeAssert.ok(!check({ event: { ...run, conclusion: "cancelled" } }));
});

NodeTest.it("never retries a mixed failure, started job, or incomplete job list", () => {
  NodeAssert.ok(
    !check({ jobs: [cancelled, { ...cancelled, conclusion: "failure", runner_id: 12 }] }),
  );
  NodeAssert.ok(!check({ jobs: [{ ...cancelled, steps: [{}] }] }));
  NodeAssert.ok(!check({ jobs: [] }));
  NodeAssert.ok(!check({ total: 101 }));
  NodeAssert.ok(!check({ jobs: [{ conclusion: "success" }, { conclusion: "skipped" }] }));
});

NodeTest.it("rejects stale events, newer runs, unrelated workflows and a fourth retry", () => {
  NodeAssert.ok(!check({ latest: { ...run, status: "queued" } }));
  NodeAssert.ok(!check({ latest: { ...run, run_attempt: 2 } }));
  NodeAssert.ok(!check({ latest: { ...run, id: 43 } }));
  NodeAssert.ok(!check({ event: { ...run, path: ".github/workflows/ci.yml" } }));
  NodeAssert.ok(!check({ event: { ...run, run_attempt: 4 } }));
});
