import { thrownErrorMessage } from "@t3tools/client-runtime/errors";
import { settlePromise } from "@t3tools/client-runtime/state/runtime";
import type { DesktopSshHostKeyPromptRequest } from "@t3tools/contracts";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import * as Cause from "effect/Cause";
import { msg, T, useGT, Var } from "gt-react";
import { useRef, useState, useSyncExternalStore } from "react";

import { useDeadlinePassed } from "../../hooks/useDeadline";
import { m } from "../../i18n/messages";
import { Alert, AlertDescription } from "../ui/alert";
import { Button } from "../ui/button";
import {
  Dialog,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
} from "../ui/dialog";
import { createSshPromptQueue } from "./sshPromptQueue";

const promptQueue = createSshPromptQueue<DesktopSshHostKeyPromptRequest>();

export function startSshHostKeyPromptQueue(): () => void {
  const bridge = window.desktopBridge;
  if (!bridge) return () => undefined;
  return promptQueue.start(bridge.onSshHostKeyPrompt, bridge.onSshHostKeyPromptSettled);
}

export function SshHostKeyPromptDialog() {
  const queue = useSyncExternalStore(promptQueue.subscribe, promptQueue.read, promptQueue.read);
  const currentRequest = queue[0] ?? null;
  if (!currentRequest) return null;
  return <ActiveSshHostKeyPrompt key={currentRequest.requestId} request={currentRequest} />;
}

function ActiveSshHostKeyPrompt({ request }: { readonly request: DesktopSshHostKeyPromptRequest }) {
  const gt = useGT();
  const [isResponding, setIsResponding] = useState(false);
  const [responseError, setResponseError] = useState<string | null>(null);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const expiresAtMs = Date.parse(request.expiresAt);
  const isExpired = useDeadlinePassed(Number.isFinite(expiresAtMs) ? expiresAtMs : null);

  const respond = async (trust: boolean) => {
    if (isResponding) return;
    setIsResponding(true);
    setResponseError(null);
    const requestId = request.requestId;
    const result = await settlePromise(async () =>
      window.desktopBridge?.resolveSshHostKeyPrompt(requestId, trust),
    );
    if (AsyncResult.isSuccess(result) || !trust) {
      promptQueue.remove(requestId);
    } else {
      setResponseError(
        thrownErrorMessage(Cause.squash(result.cause), m) ??
          m(msg("Could not trust the new host key.")),
      );
    }
    setIsResponding(false);
  };

  const cancel = () => {
    if (isExpired) {
      promptQueue.remove(request.requestId);
      return;
    }
    void respond(false);
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) cancel();
      }}
    >
      <DialogPopup className="max-w-md" initialFocus={cancelRef} showCloseButton={false}>
        <DialogHeader>
          <DialogTitle>
            <T>SSH host key changed</T>
          </DialogTitle>
          <DialogDescription>
            <T>
              <code>
                <Var>{request.destination}</Var>
              </code>{" "}
              sent a host key that does not match the one saved in{" "}
              <code className="break-all">
                <Var>{request.knownHostsFile}</Var>
              </code>
              .
            </T>
          </DialogDescription>
        </DialogHeader>
        <DialogPanel scrollFade={false}>
          <div className="space-y-3">
            <Alert variant="warning">
              <AlertDescription>
                <T>
                  A changed key can mean someone is intercepting the connection (a man-in-the-middle
                  attack). Trust it only if you expect the change, such as after the machine was
                  rebuilt.
                </T>
              </AlertDescription>
            </Alert>
            <dl className="space-y-2 text-sm">
              <div>
                <dt className="text-xs text-muted-foreground">
                  <T>Key type</T>
                </dt>
                <dd className="font-mono">{request.keyType}</dd>
              </div>
              <div>
                <dt className="text-xs text-muted-foreground">
                  <T>New fingerprint</T>
                </dt>
                <dd className="font-mono break-all select-all">{request.fingerprint}</dd>
              </div>
            </dl>
            {isExpired ? (
              <p className="text-sm text-destructive">
                <T>This prompt expired. Try connecting again.</T>
              </p>
            ) : responseError ? (
              <p className="text-sm text-destructive">{responseError}</p>
            ) : null}
          </div>
        </DialogPanel>
        <DialogFooter>
          <Button
            ref={cancelRef}
            disabled={isResponding}
            type="button"
            variant="outline"
            onClick={cancel}
          >
            {isExpired ? gt("Dismiss") : gt("Cancel")}
          </Button>
          <Button
            disabled={isResponding || isExpired}
            type="button"
            onClick={() => void respond(true)}
          >
            <T>Trust new key</T>
          </Button>
        </DialogFooter>
      </DialogPopup>
    </Dialog>
  );
}
