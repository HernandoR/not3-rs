import { settlePromise, squashAtomCommandFailure } from "@t3tools/client-runtime/state/runtime";
import { managedUpdatesDenial } from "@t3tools/client-runtime/contract-labels";
import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import type { EnvironmentId } from "@t3tools/contracts";
import { BRAND_NAME } from "@t3tools/shared/brand";
import * as Option from "effect/Option";
import { useGT, useMessages } from "gt-react";
import { useState } from "react";

import { managedUpdateTarget, reconnectManagedServer } from "./RemoteServerUpdate.logic";
import { APP_VERSION } from "~/branding";
import { environmentCatalog } from "~/connection/catalog";
import { isDesktopLocalConnectionTarget } from "~/connection/desktopLocal";
import { useEnvironment } from "~/state/environments";
import { useManagedPolicy } from "~/state/managedPolicy";
import { usePreparedConnection } from "~/state/session";
import { useAtomCommand } from "~/state/use-atom-command";
import { Button } from "./ui/button";
import { toastManager } from "./ui/toast";

export function RemoteServerUpdate({ environmentId }: { readonly environmentId: EnvironmentId }) {
  const gt = useGT();
  const messages = useMessages();
  const environment = useEnvironment(environmentId);
  const prepared = Option.getOrNull(usePreparedConnection(environmentId));
  const enable = useAtomCommand(environmentCatalog.setEnabled, "Resume SSH environment");
  const denial = managedUpdatesDenial(useManagedPolicy(environmentId), messages);
  const retry = useAtomCommand(environmentCatalog.retryNow, "Reconnect SSH environment");
  const [pending, setPending] = useState(false);
  const entry = environment?.entry;
  if (
    entry &&
    (entry.target._tag === "PrimaryConnectionTarget" ||
      isDesktopLocalConnectionTarget(entry.target))
  )
    return null;

  const connectionId =
    entry?.serverUpgrade !== undefined
      ? entry.serverUpgrade.managedSshConnectionId
      : prepared?.managedSshConnectionId;
  const target = managedUpdateTarget(entry, connectionId);
  const bridge = window.desktopBridge;
  if (denial !== undefined || !bridge || !target) {
    return (
      <span className="mt-1 block wrap-anywhere text-xs text-muted-foreground">
        {denial ??
          gt`Update the ${{ brand: BRAND_NAME }} app that started the server, then restart and reconnect. For a standalone server, stop it and run this on the host with the original options, then reconnect.`}
        {denial === undefined ? (
          <code className="mt-1 block">pnpm dlx @not3code/not3@{APP_VERSION}</code>
        ) : null}
      </span>
    );
  }

  async function reconnect() {
    if (pending || !bridge || !target) return;
    setPending(true);
    const result = await settlePromise(() =>
      reconnectManagedServer(bridge, target, () =>
        entry?.serverUpgrade ? enable({ environmentId, enabled: true }) : retry(environmentId),
      ),
    );
    setPending(false);
    if (result._tag === "Failure") {
      const error = squashAtomCommandFailure(result);
      toastManager.add({
        type: "error",
        title: gt`Server update failed.`,
        description: thrownErrorMessage(error, messages) ?? String(error),
      });
    }
  }
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
      <Button
        type="button"
        size="xs"
        variant="outline"
        disabled={pending}
        onClick={() => void reconnect()}
      >
        {pending ? gt`Reconnecting` : gt`Reconnect and update`}
      </Button>
      {gt`Reconnecting installs the server bundled with this app. A restart may interrupt running tasks.`}
    </div>
  );
}
