import { BRAND_NAME } from "@t3tools/shared/brand";
import { useGT } from "gt-react";
import { TriangleAlertIcon, XIcon } from "lucide-react";
import { useState, useSyncExternalStore } from "react";

import { Alert, AlertAction, AlertDescription } from "../ui/alert";
import { Button } from "../ui/button";

const subscribe = (listener: () => void) =>
  window.desktopBridge?.onCredentialStoreUnavailableChange?.(listener) ?? (() => {});
const readUnavailable = (): boolean =>
  window.desktopBridge?.getCredentialStoreUnavailable?.() ?? false;

/**
 * Tells the user once that the OS credential store failed: sign-ins and keys saved from now on
 * last only until the app quits.
 */
export function CredentialStoreNotice() {
  const unavailable = useSyncExternalStore(subscribe, readUnavailable, () => false);
  const [dismissed, setDismissed] = useState(false);
  const gt = useGT();
  if (!unavailable || dismissed) return null;

  return (
    <div className="fixed inset-x-0 bottom-4 z-50 flex justify-center px-4">
      <Alert variant="warning" surface="glass" className="max-w-lg" role="status">
        <TriangleAlertIcon />
        <AlertDescription>
          {gt(
            "{brand} could not use the system credential store. Saved sign-ins last only until {brand} quits.",
            { brand: BRAND_NAME },
          )}
        </AlertDescription>
        <AlertAction>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={gt("Dismiss")}
            onClick={() => setDismissed(true)}
          >
            <XIcon />
          </Button>
        </AlertAction>
      </Alert>
    </div>
  );
}
