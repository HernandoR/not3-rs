import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import { m } from "~/i18n/messages";
import { useAtomValue } from "@effect/atom-react";
import {
  isAtomCommandInterrupted,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import {
  databaseReclaimMinutes,
  isDatabaseReclaimPrepared,
  type DatabaseStorageStatus,
  type EnvironmentId,
} from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { T, useGT, Var } from "gt-react";
import { type ReactNode, useState } from "react";

import { useLocalStorage } from "../../hooks/useLocalStorage";
import { serverEnvironment } from "../../state/server";
import { useAtomCommand } from "../../state/use-atom-command";
import {
  AlertDialog,
  AlertDialogClose,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogPopup,
  AlertDialogTitle,
} from "../ui/alert-dialog";
import { Button } from "../ui/button";
import { toastManager } from "../ui/toast";
import { SettingsRow, SettingsSection } from "./settingsLayout";
import { BRAND_NAME } from "@t3tools/shared/brand";

const DismissedEnvironmentIds = Schema.Array(Schema.String);

const formatGiB = (bytes: number) => `${(bytes / 1024 ** 3).toFixed(1)} GiB`;

/** Offers to reclaim the space on every machine whose database still holds at least 1 GiB of freed pages. */
export function DatabaseStorageNotice({
  environments,
}: {
  environments: ReadonlyArray<{ readonly environmentId: EnvironmentId; readonly label: string }>;
}) {
  const gt = useGT();
  const environmentIds = environments.map((environment) => environment.environmentId);
  const recommendations = useAtomValue(
    serverEnvironment.databaseCompactionRecommendations(JSON.stringify(environmentIds)),
  );
  const [dismissed, setDismissed] = useLocalStorage(
    "database-storage-notice-dismissed",
    [],
    DismissedEnvironmentIds,
  );
  const visible = recommendations
    .filter((recommendation) => !dismissed.includes(recommendation.environmentId))
    .map((recommendation) => ({
      ...recommendation,
      label:
        environments.find(
          (environment) => environment.environmentId === recommendation.environmentId,
        )?.label ?? recommendation.environmentId,
    }));
  if (visible.length === 0) return null;
  return (
    <SettingsSection id="storage-database" title={gt`Database`}>
      <SettingsRow
        title={gt`Reclaim freed database space`}
        description={gt`These databases still hold space freed by history cleanup.`}
      />
      {visible.map(({ environmentId, status, label, reclaimable }) => {
        const dismiss = (
          <Button
            variant="ghost"
            size="xs"
            onClick={() => setDismissed((current) => [...current, environmentId])}
          >
            <T>Dismiss</T>
          </Button>
        );
        return reclaimable ? (
          <ReclaimRow
            key={`${environmentId}:${status.reclaimMode ?? "restart"}`}
            environmentId={environmentId}
            label={label}
            status={status}
            dismiss={dismiss}
          />
        ) : (
          <SettingsRow
            key={environmentId}
            title={gt`${{ amount: formatGiB(status.reclaimableBytes) }} on ${{ environment: label }}`}
            description={gt`Ask an administrator on this machine to reclaim the space.`}
            control={dismiss}
          />
        );
      })}
    </SettingsSection>
  );
}

function ReclaimRow({
  environmentId,
  label,
  status,
  dismiss,
}: {
  readonly environmentId: EnvironmentId;
  readonly label: string;
  readonly status: DatabaseStorageStatus;
  readonly dismiss: ReactNode;
}) {
  const gt = useGT();
  const reclaim = useAtomCommand(serverEnvironment.reclaimDatabaseSpace, { reportFailure: false });
  const [confirming, setConfirming] = useState(false);
  const [request, setRequest] = useState<"idle" | "busy" | "prepared" | "sent">("idle");
  const mode = status.reclaimMode ?? "restart";
  const minutes = databaseReclaimMinutes(status);
  const amount = formatGiB(status.reclaimableBytes);
  const prepared = gt`Restart the server on ${{ environment: label }} to finish reclaiming space.`;
  const explanation =
    mode === "online"
      ? gt`This database shrinks automatically. You can reclaim space now while the server stays online.`
      : mode === "next-start"
        ? gt`The server will reclaim space the next time it starts. Preparing the repair leaves it running.`
        : gt`Restarts ${{ brand: BRAND_NAME }} there. It will be offline for about ${{ minutes }} min.`;
  // A server can return its host-only CLI fallback in an error. It is not a Ferrum repair command.
  const failureText = (message: string) =>
    (status.compactCommand && message.includes(status.compactCommand)) ||
    /\bt3\s+doctor\b/i.test(message)
      ? gt`An error occurred.`
      : message;
  const start = async () => {
    setConfirming(false);
    setRequest("busy");
    const result = await reclaim({ environmentId, input: {} });
    if (isAtomCommandInterrupted(result)) {
      setRequest("idle");
      return;
    }
    if (result._tag === "Success") {
      if (mode === "online") {
        setRequest("idle");
        toastManager.add({
          type: "success",
          title: gt`Database cleanup finished on ${{ environment: label }}.`,
        });
      } else if (mode === "next-start") {
        setRequest("prepared");
        toastManager.add({ type: "info", title: prepared });
      } else {
        setRequest("sent");
        toastManager.add({
          type: "success",
          title: gt`Reclaiming ${{ amount }} on ${{ environment: label }}`,
          description: gt`${{ brand: BRAND_NAME }} there restarts and is back in about ${{ minutes }} min.`,
        });
      }
      return;
    }
    const error = squashAtomCommandFailure(result);
    if (!status.incrementalVacuumEnabled && isDatabaseReclaimPrepared(error)) {
      setRequest("prepared");
      toastManager.add({ type: "info", title: prepared });
      return;
    }
    setRequest("idle");
    toastManager.add({
      type: "error",
      title: gt`Could not reclaim space on ${{ environment: label }}`,
      description:
        error instanceof Error
          ? failureText(thrownErrorMessage(error, m) ?? error.message)
          : gt`An error occurred.`,
    });
  };
  return (
    <SettingsRow
      title={gt`${{ amount }} on ${{ environment: label }}`}
      description={
        request === "prepared"
          ? prepared
          : status.reclaimFailure === undefined
            ? explanation
            : gt`The last attempt failed: ${{ reason: failureText(status.reclaimFailure) }}`
      }
      control={
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant="outline"
            size="xs"
            disabled={
              request === "busy" ||
              request === "prepared" ||
              (request === "sent" && status.reclaimFailure === undefined)
            }
            onClick={() => setConfirming(true)}
          >
            {request === "busy"
              ? gt`Working…`
              : request === "sent" && status.reclaimFailure === undefined
                ? gt`Restarting…`
                : request === "prepared"
                  ? gt`Restart required`
                  : gt`Reclaim`}
          </Button>
          {dismiss}
          <AlertDialog open={confirming} onOpenChange={setConfirming}>
            <AlertDialogPopup>
              <AlertDialogHeader>
                <AlertDialogTitle>
                  <T>
                    Reclaim <Var>{amount}</Var> on <Var>{label}</Var>?
                  </T>
                </AlertDialogTitle>
                <AlertDialogDescription>
                  {mode === "restart" ? (
                    <T>
                      <Var>{BRAND_NAME}</Var> on <Var>{label}</Var> stops, rebuilds its database,
                      and starts again. It will be offline for about <Var>{minutes}</Var> min.
                      Running agents stop when it restarts.
                    </T>
                  ) : (
                    explanation
                  )}
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogClose render={<Button variant="outline" />}>
                  <T>Cancel</T>
                </AlertDialogClose>
                <Button onClick={() => void start()}>
                  {mode === "online" ? (
                    gt`Reclaim now`
                  ) : mode === "next-start" ? (
                    gt`Prepare repair`
                  ) : (
                    <T>Restart and reclaim</T>
                  )}
                </Button>
              </AlertDialogFooter>
            </AlertDialogPopup>
          </AlertDialog>
        </div>
      }
    />
  );
}
