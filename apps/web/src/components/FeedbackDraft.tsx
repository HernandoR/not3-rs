import { useGT } from "gt-react";
import { ExternalLinkIcon } from "lucide-react";
import { useEffect, useState } from "react";

import { buildFeedbackDraft, feedbackEnvironment, readFeedbackLog } from "../lib/feedback";
import { ensureLocalApi } from "../localApi";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";

export function FeedbackDraft({ startupFailed = false }: { readonly startupFailed?: boolean }) {
  const gt = useGT();
  const [withLog, setWithLog] = useState<ReturnType<typeof buildFeedbackDraft> | null>(null);
  const [openFailed, setOpenFailed] = useState(false);
  const [includeLog, setIncludeLog] = useState(true);
  const [environment] = useState(feedbackEnvironment);
  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- read a snapshot of the native session log when the report opens
  useEffect(() => {
    let mounted = true;
    void readFeedbackLog(window.desktopBridge).then((log) => {
      if (mounted) setWithLog(buildFeedbackDraft(environment, log, startupFailed));
    });
    return () => {
      mounted = false;
    };
  }, [environment, startupFailed]);
  const pending = includeLog && withLog === null;
  // Freeze the startup event time along with the log so the preview, link and
  // opened draft stay identical across rerenders, even after an open failure.
  const draft = (includeLog && withLog) || buildFeedbackDraft(environment, null, startupFailed);
  return (
    <div className="flex flex-col gap-3 px-3 py-3 sm:px-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <label className="flex items-center gap-2 text-sm">
          <Checkbox checked={includeLog} onCheckedChange={setIncludeLog} />
          {gt`Include session log (times, levels and categories only)`}
        </label>
        <Button
          size="sm-multiline"
          variant="outline"
          disabled={pending}
          render={
            <a
              href={pending ? undefined : draft.href}
              target="_blank"
              rel="noreferrer noopener"
              onClick={(event) => {
                if (pending) {
                  event.preventDefault();
                  return;
                }
                if (!window.desktopBridge) return;
                event.preventDefault();
                setOpenFailed(false);
                void ensureLocalApi()
                  .shell.openExternal(draft.href)
                  .catch(() => setOpenFailed(true));
              }}
            />
          }
        >
          {pending ? gt`Loading…` : gt`Open issue draft on GitHub`}
          <ExternalLinkIcon aria-hidden className="size-3.5" />
        </Button>
      </div>
      {openFailed && (
        <p role="alert" className="text-sm text-destructive">{gt`Unable to open link.`}</p>
      )}
      <details className="text-xs text-muted-foreground">
        <summary className="cursor-pointer">{gt`Preview issue body`}</summary>
        <pre className="mt-2 max-h-60 overflow-auto rounded-md bg-muted p-3 select-text">
          {draft.body}
        </pre>
      </details>
    </div>
  );
}
