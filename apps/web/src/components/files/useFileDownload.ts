import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import type { EnvironmentId } from "@t3tools/contracts";
import { useGT } from "gt-react";

import { m } from "~/i18n/messages";

import { downloadMedia } from "../media/mediaContent";
import { toastManager } from "../ui/toast";
import { useFileUrl } from "./useFileUrl";

export function useFileDownload(environmentId: EnvironmentId | null) {
  const gt = useGT();
  const fileUrl = useFileUrl(environmentId);
  if (fileUrl === null) return null;
  return (cwd: string, filePath: string | Promise<string>) =>
    void (async () => {
      const path = await filePath;
      await downloadMedia(await fileUrl(cwd, path), path.split(/[\\/]/).at(-1) || path);
    })().catch((cause: unknown) =>
      toastManager.add({
        type: "error",
        title: gt`Could not download file`,
        description: thrownErrorMessage(cause, m) ?? gt`Please try again.`,
      }),
    );
}
