import { AuthProvidersManageScope } from "@t3tools/contracts";
import { readEnvironmentScope, useEnvironmentScope } from "../../state/session";
import { useAtomValue } from "@effect/atom-react";
import {
  ProviderDriverKind,
  ProviderInstanceId,
  type EnvironmentId,
  type ServerProvider,
} from "@t3tools/contracts";
import { T, useGT } from "gt-react";
import { useRef, useState, type ReactNode } from "react";

import { usePersistEnvironmentProviderInstanceMutation } from "../../hooks/useSettings";
import { randomUUID } from "../../lib/utils";
import { serverEnvironment } from "../../state/server";
import { supportsIsolatedCodexAccounts } from "./CodexSetupSection.logic";
import { RemoteServerUpdate } from "../RemoteServerUpdate";
import { Button } from "../ui/button";
import { Dialog } from "../ui/dialog";
import { Input } from "../ui/input";
import { WizardFooter, WizardHeader, WizardPanel, WizardPopup } from "../ui/wizard";
import { MultipleAccountsNote } from "./MultipleAccountsNote";
import { SettingsRow } from "./settingsLayout";

const CODEX_DRIVER_KIND = ProviderDriverKind.make("codex");

export function AddCodexAccountDialog({
  environmentId,
  onClose,
  renderSetup,
  onAccountCreated,
}: {
  readonly environmentId: EnvironmentId;
  readonly onClose: () => void;
  // Told when the account is created; the dialog then runs its own sign-in.
  readonly onAccountCreated?:
    | ((instanceId: ProviderInstanceId, displayName: string) => void)
    | undefined;
  readonly renderSetup: (
    instanceId: ProviderInstanceId,
    provider: ServerProvider,
    onConnected: () => void,
  ) => ReactNode;
}) {
  const gt = useGT();
  const canManageProviders = useEnvironmentScope(environmentId, AuthProvidersManageScope);
  const create = usePersistEnvironmentProviderInstanceMutation(environmentId);
  const providers = useAtomValue(serverEnvironment.providersValueAtom(environmentId));
  const creating = useRef(false);
  const [name, setName] = useState(
    () => gt({ context: "default name for a ChatGPT account" })`Personal`,
  );
  const displayName = `ChatGPT - ${name.trim()}`;
  const [id] = useState(() => ProviderInstanceId.make(`codex_${randomUUID()}`));
  const [instanceId, setInstanceId] = useState<ProviderInstanceId | null>(null);
  const [pending, setPending] = useState(false);
  const provider = providers?.find((candidate) => candidate.instanceId === instanceId);
  const [connected, setConnected] = useState(false);
  const [failed, setFailed] = useState(false);
  const isolated =
    instanceId && provider
      ? supportsIsolatedCodexAccounts(provider)
      : providers?.some(supportsIsolatedCodexAccounts) === true;
  const createAccount = async () => {
    if (
      creating.current ||
      instanceId ||
      !isolated ||
      !name.trim() ||
      !readEnvironmentScope(environmentId, AuthProvidersManageScope)
    )
      return;
    creating.current = true;
    setPending(true);
    setFailed(false);
    const result = await create({
      operation: "create",
      instanceId: id,
      instance: {
        driver: CODEX_DRIVER_KIND,
        displayName,
        enabled: true,
        config: { enabled: true, setupMode: "managed" },
      },
    });
    if (result._tag === "Success") {
      onAccountCreated?.(id, displayName);
      setInstanceId(id);
    } else {
      creating.current = false;
      setFailed(true);
    }
    setPending(false);
  };

  return (
    <Dialog
      open={!connected}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      onOpenChangeComplete={(open) => {
        if (!open && connected) onClose();
      }}
    >
      <WizardPopup size="wide">
        <WizardHeader
          title={instanceId ? displayName : gt`Add ChatGPT account`}
          description={gt`Each account has its own Codex instance and sign-in. Choose the other account on the sign-in page.`}
        />
        <WizardPanel>
          {!isolated ? (
            <SettingsRow
              title={gt`ChatGPT account`}
              description={gt`Upgrade Ferrum on this environment to add a ChatGPT account with its own sign-in.`}
              status={<RemoteServerUpdate environmentId={environmentId} />}
            />
          ) : instanceId ? (
            provider?.setup ? (
              renderSetup(instanceId, provider, () => setConnected(true))
            ) : (
              <SettingsRow title={gt`Codex runtime`} description={gt`Preparing managed setup.`} />
            )
          ) : (
            <form
              id="add-codex-account"
              className="grid gap-3"
              onSubmit={(event) => {
                event.preventDefault();
                void createAccount();
              }}
            >
              <SettingsRow
                title={gt`Account name`}
                description={gt`Shown in the provider list and model picker.`}
                control={
                  <Input
                    aria-label={gt`Account name`}
                    value={name}
                    disabled={pending}
                    onChange={(event) => setName(event.target.value)}
                    placeholder={gt`e.g. Personal or Work`}
                  />
                }
              />
              {failed ? (
                <p role="alert">
                  <T>Could not add the ChatGPT account. Try again.</T>
                </p>
              ) : null}
              <MultipleAccountsNote environmentId={environmentId} driver={CODEX_DRIVER_KIND} />
            </form>
          )}
        </WizardPanel>
        <WizardFooter>
          {!isolated ? (
            <Button variant="outline" onClick={onClose}>
              <T>Close</T>
            </Button>
          ) : instanceId ? (
            <Button variant="outline" onClick={onClose}>
              <T>Finish later</T>
            </Button>
          ) : (
            <>
              <Button variant="outline" disabled={pending} onClick={onClose}>
                <T>Cancel</T>
              </Button>
              <Button
                type="submit"
                form="add-codex-account"
                disabled={pending || !name.trim() || !canManageProviders}
              >
                {pending ? gt`Adding account…` : gt`Continue`}
              </Button>
            </>
          )}
        </WizardFooter>
      </WizardPopup>
    </Dialog>
  );
}
