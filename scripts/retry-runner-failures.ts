import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";

interface Run {
  id: number;
  workflow_id: number;
  path: string;
  run_attempt: number;
  status: string;
  conclusion: string | null;
}

interface Job {
  id: number;
  conclusion: string | null;
  runner_id: number | null;
  steps: unknown[];
}

const allocationFailure =
  "The job was not acquired by Runner of type hosted even after multiple attempts";
const workflows = [".github/workflows/release.yml", ".github/workflows/release-cache.yml"];

// A failed-jobs rerun includes every failed job and its dependents. Reject mixed failures.
export function shouldRetry(run: Run, get: (path: string) => unknown): boolean {
  if (!workflows.includes(run.path) || run.conclusion !== "failure" || run.run_attempt > 3)
    return false;

  const base = `actions/runs/${run.id}`;
  const { jobs, total_count } = get(`${base}/attempts/${run.run_attempt}/jobs?per_page=100`) as {
    jobs: Job[];
    total_count: number;
  };
  if (jobs.length !== total_count) return false;
  const failed = jobs.filter((job) => job.conclusion !== "success" && job.conclusion !== "skipped");
  if (!failed.length) return false;
  for (const job of failed) {
    if (
      (job.conclusion !== "cancelled" && job.conclusion !== "failure") ||
      job.runner_id ||
      job.steps.length
    )
      return false;
    const annotations = get(`check-runs/${job.id}/annotations?per_page=100`) as {
      message: string;
    }[];
    if (!annotations.some(({ message }) => message.includes(allocationFailure))) return false;
  }

  // A queued event may outlive a manual rerun or a newer release/cache build.
  const { workflow_runs } = get(`actions/workflows/${run.workflow_id}/runs?per_page=1`) as {
    workflow_runs: Run[];
  };
  const latest = workflow_runs[0];
  return (
    latest?.id === run.id &&
    latest.run_attempt === run.run_attempt &&
    latest.status === "completed" &&
    latest.conclusion === "failure"
  );
}

if (import.meta.main) {
  const { workflow_run: run } = JSON.parse(
    NodeFS.readFileSync(process.env.GITHUB_EVENT_PATH!, "utf8"),
  ) as {
    workflow_run: Run;
  };
  const api = (path: string, ...args: string[]) =>
    NodeChildProcess.execFileSync("gh", ["api", `repos/{owner}/{repo}/${path}`, ...args], {
      encoding: "utf8",
    });
  if (shouldRetry(run, (path) => JSON.parse(api(path)))) {
    console.log(`Retrying failed jobs for run ${run.id} after attempt ${run.run_attempt}.`);
    api(`actions/runs/${run.id}/rerun-failed-jobs`, "--method", "POST");
  } else {
    console.log(`Run ${run.id} does not qualify for a runner allocation retry.`);
  }
}
