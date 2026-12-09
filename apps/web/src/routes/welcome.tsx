import { createFileRoute, redirect, useLocation, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { EnvironmentId } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import * as Option from "effect/Option";

import { NoProjectsHero } from "../components/NoProjectsHero";
import { WelcomePage } from "../components/onboarding/WelcomePage";
import { useNewThreadHandler } from "../hooks/useHandleNewThread";
import { useEnvironments, usePrimaryEnvironmentId } from "../state/environments";

const decodeEnvironmentId = Schema.decodeOption(EnvironmentId);

export const Route = createFileRoute("/welcome")({
  beforeLoad: ({ context }) => {
    const { authGateState } = context;
    if (authGateState.status !== "authenticated" && authGateState.status !== "hosted-static") {
      throw redirect({ to: "/pair", replace: true });
    }
  },
  // Settings opens the page for a chosen computer; without one it sets up this machine.
  validateSearch: (search: Record<string, unknown>): { environment?: string } =>
    typeof search.environment === "string" && search.environment.length > 0
      ? { environment: search.environment }
      : {},
  component: WelcomeRouteView,
});

function WelcomeRouteView() {
  const navigate = useNavigate();
  const hash = useLocation({ select: (location) => location.hash });
  // A ChatGPT sign-in returns here with the computer it set up.
  const resumeEnvironmentId = hash.startsWith("agents:")
    ? Option.getOrUndefined(decodeEnvironmentId(hash.slice("agents:".length)))
    : undefined;
  const searchEnvironment = Route.useSearch({ select: (search) => search.environment });
  const requestedEnvironmentId =
    searchEnvironment === undefined
      ? undefined
      : Option.getOrUndefined(decodeEnvironmentId(searchEnvironment));
  const primaryEnvironmentId = usePrimaryEnvironmentId();
  const { environments, isReady } = useEnvironments();
  // Trust an id only once the catalog has it; an unknown computer falls back to this one.
  const waitingForCatalog =
    !isReady &&
    (resumeEnvironmentId !== undefined ||
      requestedEnvironmentId !== undefined ||
      primaryEnvironmentId === null);
  const isKnown = (candidate: EnvironmentId | undefined) =>
    candidate !== undefined &&
    environments.some((environment) => environment.environmentId === candidate);
  const environmentId =
    (isKnown(resumeEnvironmentId) ? resumeEnvironmentId : undefined) ??
    (isKnown(requestedEnvironmentId) ? requestedEnvironmentId : undefined) ??
    primaryEnvironmentId;
  // The root can remount this pending outlet after navigation; do not reopen setup.
  const isWelcomeRoute = useLocation({ select: (location) => location.pathname === "/welcome" });
  const [dismissed, setDismissed] = useState(false);
  const openNewThread = useNewThreadHandler();
  if (waitingForCatalog) return null;
  if (environmentId === null || !isWelcomeRoute || dismissed) return <NoProjectsHero />;
  return (
    <WelcomePage
      key={environmentId}
      environmentId={environmentId}
      onDone={async (projectRef) => {
        setDismissed(true);
        if (projectRef !== undefined) {
          await openNewThread(projectRef, { replace: true }).catch(() =>
            navigate({ to: "/", replace: true }),
          );
          return;
        }
        await navigate({ to: "/", replace: true });
      }}
    />
  );
}
