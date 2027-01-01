import type { EnvironmentId } from "@t3tools/contracts";
import { fileBasename } from "@t3tools/shared/path";
import { Schema } from "effect";
import { msg } from "gt-react";

import { m } from "~/i18n/messages";
import { readHostEnvironmentId } from "~/state/primaryEnvironment";

import { toastManager } from "../ui/toast";
import { ClipboardFileError, readClipboardFile } from "./clipboardFile";
import { useFileUrl } from "./useFileUrl";

export function canCopyFiles(): boolean {
  return typeof window !== "undefined" && typeof window.desktopBridge?.copyFile === "function";
}

const isClipboardFileError = Schema.is(ClipboardFileError);
let activeCopy: AbortController | undefined;
function failureMessage(reason: string) {
  switch (reason) {
    case "permission":
      return m(msg("This connection cannot read host files."));
    case "web-page":
      return m(msg("This link returned a web page instead of media. Open the original URL."));
    case "too-large":
      return m(msg("You can copy files up to 32 MiB."));
    case "write-failed":
      return m(msg("The file could not be saved on this computer. Check its free disk space."));
    case "fetch":
      return m(msg("The file could not be fetched. Check the connection and try again."));
    default:
      return m(msg("Please try again."));
  }
}

/** Resolve a fresh signed grant just before copying, even on the local machine. */
export async function copyFileToClipboard(
  environmentId: EnvironmentId,
  source: () => Promise<{ name: string; url: string }>,
): Promise<void> {
  if (!canCopyFiles()) return;
  activeCopy?.abort();
  const controller = new AbortController();
  activeCopy = controller;
  const local = environmentId === readHostEnvironmentId();
  let toast: string | undefined;
  const showProgress = () => {
    toast = toastManager.add({
      type: "loading",
      title: local ? m(msg("Copying file…")) : m(msg("Downloading file…")),
      ...(!local && { description: m(msg("You can paste it when the download finishes.")) }),
    });
  };
  const progress = local ? setTimeout(showProgress, 300) : undefined;
  if (!local) showProgress();
  const timeout = setTimeout(() => controller.abort(), 60_000);
  try {
    const { name, url } = await Promise.race([
      source(),
      new Promise<never>((_resolve, reject) => {
        controller.signal.addEventListener("abort", () => reject(controller.signal.reason), {
          once: true,
        });
      }),
    ]);
    controller.signal.throwIfAborted();
    const data = await readClipboardFile(environmentId, url, controller.signal);
    controller.signal.throwIfAborted();
    const result = await window.desktopBridge?.copyFile?.({ name, data });
    if (result === "superseded" || activeCopy !== controller) return;
    toastManager.add(
      result === "copied"
        ? { id: toast, type: "success", title: m(msg("File copied")), description: name }
        : {
            id: toast,
            type: "error",
            title: m(msg("Could not copy file")),
            description: failureMessage(result ?? ""),
          },
    );
    toast = undefined;
  } catch (cause) {
    if (activeCopy !== controller) return;
    // A network error can include the signed URL. Never echo it in a toast.
    toastManager.add({
      id: toast,
      type: "error",
      title: m(msg("Could not copy file")),
      description: failureMessage(isClipboardFileError(cause) ? cause.reason : "fetch"),
    });
    toast = undefined;
  } finally {
    clearTimeout(timeout);
    clearTimeout(progress);
    if (toast !== undefined) toastManager.close(toast);
    if (activeCopy === controller) activeCopy = undefined;
  }
}

export function useFileCopy(environmentId: EnvironmentId | null) {
  const fileUrl = useFileUrl(environmentId);
  if (environmentId === null || fileUrl === null || !canCopyFiles()) return null;
  return (cwd: string, filePath: string | Promise<string>) =>
    void copyFileToClipboard(environmentId, async () => {
      const path = await filePath;
      return { url: await fileUrl(cwd, path), name: fileBasename(path) };
    });
}
