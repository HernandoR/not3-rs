// Build release notes for the updater separately from the GitHub installation guide.
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";

function git(...args: string[]) {
  return NodeChildProcess.execFileSync("git", args, { encoding: "utf8" }).trim();
}

export function releaseSummary(tag: string, feedVersion: string, history: string) {
  const version = tag.replace(/^v/, "");
  if (!/^v\d+\.\d+\.\d+(-[\w.-]+)?$/.test(tag) || feedVersion.replace(/^v/, "") !== version) {
    return null;
  }
  const changes = new Set<string>();
  for (const record of history.split("\0")) {
    const [subject, body] = record.trim().split("\x1f");
    const title = subject?.startsWith("Merge pull request #")
      ? body?.trim().split("\n")[0]
      : subject;
    if (title && !/^(?:Prepare |chore\(release\): )v?\d+\.\d+\.\d+\b/i.test(title))
      changes.add(title.slice(0, 240));
  }
  return changes.size
    ? { version, items: [...changes].slice(0, 12), totalItems: changes.size }
    : null;
}

if (import.meta.main) {
  const tag = process.env.TAG ?? "";
  const feed = JSON.parse(NodeFS.readFileSync("latest.json", "utf8"));
  const ref = `refs/tags/${tag}`;
  // Stable notes include changes since the previous stable, even if beta builds intervened.
  const previous = git(
    "describe",
    "--first-parent",
    "--abbrev=0",
    "--tags",
    "--match",
    "v[0-9]*",
    ...(tag.includes("-") ? [] : ["--exclude", "v*-*"]),
    `${ref}^`,
  );
  const history = git("log", "--first-parent", "--format=%s%x1f%b%x00", `${previous}..${ref}`);
  const summary = releaseSummary(tag, feed.version, history);
  if (summary) {
    feed.releaseSummary = summary;
    NodeFS.writeFileSync("latest.json.new", JSON.stringify(feed));
    NodeFS.renameSync("latest.json.new", "latest.json");
  }
}
