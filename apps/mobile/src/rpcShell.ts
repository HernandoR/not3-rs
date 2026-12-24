// A live protocol-2 shell contains only project/thread metadata. Discard it
// on disconnect so a new socket always starts with a fresh snapshot.
import type { Thread } from "./types.ts";

export type Row = Record<string, unknown>;
export function isRow(value: unknown): value is Row {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
export function rows(value: unknown): Row[] {
  if (!Array.isArray(value) || !value.every(isRow)) throw new Error("Malformed server response.");
  return value;
}
export function string(value: unknown): string {
  if (typeof value !== "string") throw new Error("Malformed server response.");
  return value;
}

type Entry = { id: string; title: string; projectId: string; updatedAt: string };

export class ShellIndex {
  private projects = new Map<string, string>();
  private threads = new Map<string, Entry>();
  private current: Thread[] | undefined;

  private putThread(thread: unknown) {
    if (!isRow(thread)) throw new Error("Missing thread.");
    const id = string(thread.id);
    if (thread.archivedAt || thread.deletedAt) {
      this.threads.delete(id);
    } else {
      this.threads.set(id, {
        id,
        title: string(thread.title),
        projectId: string(thread.projectId),
        updatedAt: string(thread.updatedAt),
      });
    }
  }

  private putProject(project: unknown) {
    if (!isRow(project)) throw new Error("Missing project.");
    this.projects.set(string(project.id), string(project.title));
  }

  apply(batch: unknown) {
    this.current = undefined;
    for (const event of rows(batch)) {
      switch (event.kind) {
        case "snapshot": {
          const snapshot = event.snapshot;
          if (!isRow(snapshot)) throw new Error("Missing workspace snapshot.");
          // Ferrum sends partial repository-identity updates under the same tag.
          if (!Array.isArray(event.resolvedRepositoryIdentityRoots)) {
            this.projects.clear();
            this.threads.clear();
          }
          for (const project of rows(snapshot.projects)) this.putProject(project);
          for (const thread of rows(snapshot.threads)) this.putThread(thread);
          break;
        }
        case "thread.updated":
          this.putThread(event.thread);
          break;
        case "thread.removed":
          this.threads.delete(string(event.threadId));
          break;
        case "project.updated":
          this.putProject(event.project);
          break;
        case "project.removed":
          this.projects.delete(string(event.projectId));
          break;
      }
    }
  }

  list() {
    this.current ??= Array.from(this.threads.values())
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
      .map(({ id, title, projectId }) => ({
        id,
        title,
        project: this.projects.get(projectId) ?? "",
      }));
    return this.current;
  }
}
