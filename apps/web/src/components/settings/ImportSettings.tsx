import { isAtomCommandInterrupted } from "@t3tools/client-runtime/state/runtime";
import { AuthOrchestrationOperateScope, CommandId } from "@t3tools/contracts";
import { RefreshCwIcon } from "lucide-react";
import { part, plural, T, useGT, useMessages, Var } from "gt-react";
import { useState } from "react";

import { newProjectId } from "../../lib/utils";
import {
  isNewOnboardingProject,
  onboardingProjectKey,
  resolveOnboardingProjectId,
} from "../../onboarding/projectImport.logic";
import { useProjectScans } from "../../onboarding/useProjectScans";
import { agentSessionImport } from "../../state/agentSessions";
import { readProjects, useProjects } from "../../state/entities";
import { useEnvironments, usePrimaryEnvironmentId } from "../../state/environments";
import { projectEnvironment } from "../../state/projects";
import { readEnvironmentScope, useEnvironmentsWithScope } from "../../state/session";
import { useAtomCommand } from "../../state/use-atom-command";
import {
  type ImportCandidate,
  ImportCandidateList,
  SCAN_LIMIT_MESSAGE,
  useAllImportSourcesLabel,
} from "../onboarding/ImportCandidateList";
import { Button } from "../ui/button";
import { ScrollArea } from "../ui/scroll-area";
import { toastManager } from "../ui/toast";
import { useSettingsScope } from "./SettingsScopeContext";
import { SettingsPageContainer, SettingsSection } from "./settingsLayout";

type ProjectScan = ReturnType<typeof useProjectScans>[number];

/**
 * Settings → Import: creates projects from Claude Code, Codex and Pi history and imports their
 * threads. A project that already exists imports only the sessions it does not have yet, so
 * running it again picks up new provider sessions.
 */
export function ImportSettings() {
  const gt = useGT();
  const { environments: allEnvironments } = useEnvironments();
  const { scope } = useSettingsScope();
  // A machine chosen in the settings scope picker narrows the page to it.
  const environments =
    scope.kind === "environment"
      ? allEnvironments.filter((environment) => environment.environmentId === scope.environmentId)
      : allEnvironments;
  const primaryEnvironmentId = usePrimaryEnvironmentId();
  const scans = useProjectScans(environments.map((environment) => environment.environmentId));
  const writable = useEnvironmentsWithScope(scans, AuthOrchestrationOperateScope);
  const importSourcesLabel = useAllImportSourcesLabel();

  return (
    <SettingsPageContainer>
      <p className="text-sm text-muted-foreground">
        <T>
          Add projects found in your <Var>{importSourcesLabel}</Var> history and import their
          threads. Projects that already exist only import sessions they do not have yet.
        </T>
      </p>
      {environments.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          <T>Connect an environment to import its agent history.</T>
        </p>
      ) : null}
      {scans.map((scan) => {
        const environment = environments.find(
          (entry) => entry.environmentId === scan.environmentId,
        );
        const title =
          allEnvironments.length === 1
            ? gt`Agent history`
            : scan.environmentId === primaryEnvironmentId
              ? gt`This machine`
              : (environment?.label ?? scan.environmentId);
        return (
          <EnvironmentImportSection
            key={scan.environmentId}
            title={title}
            scan={scan}
            canWrite={writable.has(scan.environmentId)}
          />
        );
      })}
    </SettingsPageContainer>
  );
}

interface ImportTotals {
  imported: number;
  skipped: number;
  failedProjects: number;
}

function EnvironmentImportSection({
  title,
  scan,
  canWrite,
}: {
  readonly title: string;
  readonly scan: ProjectScan;
  readonly canWrite: boolean;
}) {
  const gt = useGT();
  const m = useMessages();
  const projects = useProjects();
  const isNewProject = isNewOnboardingProject(projects);
  const createProject = useAtomCommand(projectEnvironment.create, { reportFailure: false });
  const importThreads = useAtomCommand(agentSessionImport, { reportFailure: false });
  const [selectedKeys, setSelectedKeys] = useState<ReadonlySet<string>>(new Set());
  const [isImporting, setIsImporting] = useState(false);

  const { environmentId } = scan;
  const candidates: ReadonlyArray<ImportCandidate> = (scan.data?.candidates ?? []).map(
    (candidate) => ({
      ...candidate,
      environmentId,
      key: onboardingProjectKey(environmentId, candidate.path),
    }),
  );
  const selected = candidates.filter((candidate) => selectedKeys.has(candidate.key));
  const newKeys = candidates
    .filter((candidate) => isNewProject(environmentId, candidate))
    .map((candidate) => candidate.key);

  const importOne = async (candidate: ImportCandidate, totals: ImportTotals) => {
    let projectId = resolveOnboardingProjectId(readProjects(), environmentId, candidate);
    if (projectId === null) {
      projectId = newProjectId();
      const created = await createProject({
        environmentId,
        input: {
          projectId,
          commandId: CommandId.make(`settings:project:create:${projectId}`),
          title: candidate.title,
          workspaceRoot: candidate.path,
          createWorkspaceRootIfMissing: false,
          defaultModelSelection: null,
        },
      });
      if (created._tag !== "Success") {
        if (!isAtomCommandInterrupted(created)) totals.failedProjects += 1;
        return;
      }
    }
    const result = await importThreads({
      environmentId,
      input: { projectId, expectedWorkspaceRoot: candidate.path },
    });
    if (result._tag === "Success") {
      totals.imported += result.value.importedCount;
      totals.skipped += result.value.skippedCount;
    } else if (!isAtomCommandInterrupted(result)) {
      totals.failedProjects += 1;
    }
  };

  const reportImport = (totals: ImportTotals, projectCount: number) => {
    const importedTitle = gt`${plural({ count: totals.imported }, { one: part`Imported ${{ count: totals.imported }} thread`, other: part`Imported ${{ count: totals.imported }} threads` })}`;
    if (totals.failedProjects === 0 && totals.skipped === 0) {
      toastManager.add({
        type: "success",
        title: importedTitle,
        description: gt`${plural({ count: projectCount }, { one: part`From ${{ count: projectCount }} project.`, other: part`From ${{ count: projectCount }} projects.` })}`,
      });
      return;
    }
    const details = [
      totals.skipped > 0
        ? gt`${plural({ count: totals.skipped }, { one: part`${{ count: totals.skipped }} thread could not be imported.`, other: part`${{ count: totals.skipped }} threads could not be imported.` })}`
        : null,
      totals.failedProjects > 0
        ? gt`${plural({ count: totals.failedProjects }, { one: part`${{ count: totals.failedProjects }} project could not be imported.`, other: part`${{ count: totals.failedProjects }} projects could not be imported.` })}`
        : null,
    ].filter((detail) => detail !== null);
    toastManager.add({
      type: "warning",
      title: totals.imported > 0 ? importedTitle : gt`Could not import thread history.`,
      description: details.join(" "),
      timeout: 0,
    });
  };

  const runImport = async () => {
    if (isImporting || selected.length === 0) return;
    if (!readEnvironmentScope(environmentId, AuthOrchestrationOperateScope)) return;
    setIsImporting(true);
    const totals: ImportTotals = { imported: 0, skipped: 0, failedProjects: 0 };
    // Atom commands resolve to a result instead of throwing, so no cleanup path is needed.
    for (const candidate of selected) {
      if (!readEnvironmentScope(environmentId, AuthOrchestrationOperateScope)) break;
      await importOne(candidate, totals);
    }
    setIsImporting(false);
    scan.refresh();
    reportImport(totals, selected.length);
    setSelectedKeys(new Set());
  };

  const refreshButton = (
    <Button
      variant="ghost"
      size="xs"
      disabled={scan.isPending || isImporting}
      onClick={scan.refresh}
      aria-label={gt`Scan again`}
    >
      <RefreshCwIcon className="size-3.5" />
      <T>Scan again</T>
    </Button>
  );

  return (
    <SettingsSection title={title} headerAction={refreshButton}>
      <div className="flex flex-col gap-2 px-4 py-3">
        {scan.isPending && candidates.length === 0 ? (
          <p className="text-sm text-muted-foreground" role="status">
            <T>Looking for projects in agent history…</T>
          </p>
        ) : scan.error !== null && candidates.length === 0 ? (
          <p className="text-sm text-muted-foreground" role="alert">
            {gt`Could not check projects. ${{ error: scan.error }}`}
          </p>
        ) : candidates.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            <T>No projects found in agent history.</T>
          </p>
        ) : !canWrite ? (
          <p className="text-sm text-muted-foreground">
            <T>This connection cannot import projects or thread history.</T>
          </p>
        ) : (
          <fieldset className="min-w-0" disabled={isImporting}>
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
              <span role="status">
                {gt`${plural({ selected: selected.length }, { one: part`${{ selected: selected.length }} of ${{ total: candidates.length }} selected`, other: part`${{ selected: selected.length }} of ${{ total: candidates.length }} selected` })}`}
              </span>
              <div className="flex items-center gap-1">
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={newKeys.length === 0}
                  onClick={() => setSelectedKeys(new Set(newKeys))}
                >
                  <T>Select new</T>
                </Button>
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={selected.length === candidates.length}
                  onClick={() =>
                    setSelectedKeys(new Set(candidates.map((candidate) => candidate.key)))
                  }
                >
                  <T>Select all</T>
                </Button>
                <Button
                  variant="ghost"
                  size="xs"
                  disabled={selected.length === 0}
                  onClick={() => setSelectedKeys(new Set())}
                >
                  <T>Select none</T>
                </Button>
              </div>
            </div>
            <ScrollArea scrollFade className="-mx-1.5 mt-1 h-auto max-h-96">
              <div className="space-y-0.5 pr-3">
                <ImportCandidateList
                  candidates={candidates}
                  selectedKeys={selectedKeys}
                  onSelectionChange={setSelectedKeys}
                />
              </div>
            </ScrollArea>
            <div className="mt-2 flex justify-end">
              <Button size="sm" disabled={selected.length === 0} onClick={() => void runImport()}>
                {isImporting
                  ? gt`Importing…`
                  : gt`${plural({ count: selected.length }, { one: part`Import ${{ count: selected.length }} project`, other: part`Import ${{ count: selected.length }} projects` })}`}
              </Button>
            </div>
          </fieldset>
        )}
        {scan.data?.truncated ? (
          <p className="text-xs text-muted-foreground" role="status">
            {m(SCAN_LIMIT_MESSAGE)}
          </p>
        ) : null}
        {scan.error !== null && candidates.length > 0 ? (
          <p className="text-sm text-muted-foreground" role="alert">
            {gt`Could not check projects again. ${{ error: scan.error }}`}
          </p>
        ) : null}
      </div>
    </SettingsSection>
  );
}
