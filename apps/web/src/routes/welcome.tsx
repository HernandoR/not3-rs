import { createFileRoute, redirect, useLocation, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { EnvironmentId, ProviderInstanceId } from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import * as Option from "effect/Option";

import { NoProjectsHero } from "../components/NoProjectsHero";
import { WelcomePage } from "../components/onboarding/WelcomePage";
import { useNewThreadHandler } from "../hooks/useHandleNewThread";
import { useEnvironments, usePrimaryEnvironmentId } from "../state/environments";

const decodeEnvironmentId = Schema.decodeOption(EnvironmentId);
const decodeProviderInstanceId = Schema.decodeUnknownOption(ProviderInstanceId);

export const Route = createFileRoute("/welcome")({
  beforeLoad: ({ context }) => {
    const { authGateState } = context;
    if (authGateState.status !== "authenticated" && authGateState.status !== "hosted-static") {
      throw redirect({ to: "/pair", replace: true });
    }
  },
  // `setup` names an agent to start setting up, as a chat banner's Set up button asks.
  // Settings opens the page for a chosen computer (`environment`); without one it sets up this
  // machine.
  validateSearch: (
    raw: Record<string, unknown>,
  ): { setup?: ProviderInstanceId | undefined; environment?: string } => ({
    setup: Option.getOrUndefined(decodeProviderInstanceId(raw.setup)),
    ...(typeof raw.environment === "string" && raw.environment.length > 0
      ? { environment: raw.environment }
      : {}),
  }),
  component: WelcomeRouteView,
});

function WelcomeRouteView() {
  const navigate = useNavigate();
  const hash = useLocation({ select: (location) => location.hash });
  const { setup: setupInstanceId, environment: searchEnvironment } = Route.useSearch();
  const requestedEnvironmentId =
    searchEnvironment === undefined
      ? undefined
      : Option.getOrUndefined(decodeEnvironmentId(searchEnvironment));
  const reviewProjects = hash.startsWith("projects:");
  const resumeAgents = hash.startsWith("agents:");
  // Sign-in and project import shortcuts carry the computer they were opened for.
  const resumeEnvironmentId =
    resumeAgents || reviewProjects
      ? Option.getOrUndefined(decodeEnvironmentId(hash.slice(hash.indexOf(":") + 1)))
      : undefined;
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
  const resumeKnown = isKnown(resumeEnvironmentId);
  // An import shortcut must never silently switch to a different computer.
  const environmentId =
    (resumeKnown ? resumeEnvironmentId : undefined) ??
    (reviewProjects
      ? null
      : ((isKnown(requestedEnvironmentId) ? requestedEnvironmentId : undefined) ??
        primaryEnvironmentId));
  // A Set up asked for one computer never starts on another.
  const setupForEnvironment = resumeAgents && !resumeKnown ? undefined : setupInstanceId;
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
      reviewProjects={reviewProjects}
      setupInstanceId={setupForEnvironment}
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
