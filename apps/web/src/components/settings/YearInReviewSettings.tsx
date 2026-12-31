import { RegistryContext, useAtomValue } from "@effect/atom-react";
import type { EnvironmentId, WrappedHistory } from "@t3tools/contracts";
import { useGT, useLocale } from "gt-react";
import { ChartColumnIcon } from "lucide-react";
import { useContext, useState } from "react";
import { Button } from "../ui/button";
import {
  Dialog,
  DialogDescription,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
  DialogTrigger,
} from "../ui/dialog";
import { Select, SelectItem, SelectPopup, SelectTrigger, SelectValue } from "../ui/select";
import { reviewReader, reviewSourcesAtom } from "./YearInReviewSettings.sources";
import { YearInReviewCard } from "./YearInReviewSettingsCard";
import { settingsScopeEnvironmentLabel } from "./settingsScopeAxis";
import { buildYearInReview, REPORT_END, REPORT_START } from "../usage/yearInReview";
import { useSearchableSetting } from "./settingsSearch";
import { SettingsRow, SettingsSection } from "./settingsLayout";

export function YearInReviewSettings() {
  const gt = useGT();
  const locale = useLocale();
  const setting = useSearchableSetting()("year-in-review");
  const [open, setOpen] = useState(false);
  const dates = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeZone: "UTC" });
  return (
    <SettingsSection {...setting} icon={<ChartColumnIcon aria-hidden className="size-4" />}>
      <SettingsRow
        title={gt`Activity`}
        description={gt`See your prompts, active days and most-used models.`}
        control={
          <Dialog open={open} onOpenChange={setOpen}>
            <DialogTrigger render={<Button size="sm" variant="outline" />}>
              {gt`View report`}
            </DialogTrigger>
            <DialogPopup className="max-w-2xl">
              <DialogHeader>
                <DialogTitle>{setting.title}</DialogTitle>
                <DialogDescription>
                  {dates.formatRange(REPORT_START, REPORT_END - 1)} UTC
                </DialogDescription>
              </DialogHeader>
              <DialogPanel>{open ? <ReviewSelection /> : null}</DialogPanel>
            </DialogPopup>
          </Dialog>
        }
      />
    </SettingsSection>
  );
}

type Selection = { value: string; ids: EnvironmentId[] };

function ReviewSelection() {
  const gt = useGT();
  const registry = useContext(RegistryContext);
  const sources = useAtomValue(reviewSourcesAtom);
  const local = sources.find((source) => source.local);
  const ready = sources.filter((source) => source.status === "ready");
  const remotes = ready.filter((source) => !source.local);
  // Freeze the list at the user's click. Newly connected computers need a
  // fresh choice. Permissions and connection state stay live on every read.
  const [selection, setSelection] = useState<Selection | null>(null);
  const value = selection?.value ?? "local";
  const ids = selection?.ids ?? (local ? [local.environmentId] : []);
  const { histories, pending, failed, missing } = useAtomValue(reviewReader(JSON.stringify(ids)));
  const current = sources.find((source) => source.environmentId === ids[0]);
  const all = value === "all";
  const options = [
    { value: "local", label: gt`This device`, ids: [] },
    ...remotes.map((source) => ({
      value: "remote:" + source.environmentId,
      label: settingsScopeEnvironmentLabel(source, remotes),
      ids: [source.environmentId],
    })),
    ...(ready.length > 1 || all
      ? [
          {
            value: "all",
            label: gt`All connected computers`,
            ids: ready.map((s) => s.environmentId),
          },
        ]
      : []),
  ];
  const selected = options.find((item) => item.value === value);
  const notice = () => {
    if (pending || (value === "local" && current?.status === "loading")) return gt`Loading…`;
    if (failed.length > 0 || (all && missing)) {
      return histories.length > 0
        ? gt`Some selected computers could not be included.`
        : gt`Could not load the annual report.`;
    }
    if (current?.status === "denied")
      return gt`This report requires permission to read diagnostics and threads.`;
    if (current?.status !== "ready") {
      if (value !== "local") return gt`Unavailable`;
      return current?.status === "outdated"
        ? gt`Update your local server to view this report.`
        : gt`Connect to your local environment to view this report.`;
    }
    return null;
  };
  const message = notice();
  return (
    <div className="space-y-4">
      {remotes.length || selection ? (
        <div data-broadcast-private className="flex items-center justify-between gap-3">
          <span className="text-sm text-muted-foreground">{gt`Computer`}</span>
          <Select
            value={value}
            onValueChange={(next) => {
              const option = options.find((item) => item.value === next);
              if (option) setSelection(option.value === "local" ? null : option);
            }}
          >
            <SelectTrigger size="sm" aria-label={gt`Computer`} className="min-w-0 max-w-2/3">
              <SelectValue>{selected?.label ?? gt`Unavailable`}</SelectValue>
            </SelectTrigger>
            <SelectPopup align="end" alignItemWithTrigger={false} data-broadcast-private>
              {options.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  <span className="truncate">{item.label}</span>
                </SelectItem>
              ))}
            </SelectPopup>
          </Select>
        </div>
      ) : null}
      {message ? (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p role={failed.length ? "alert" : "status"} className="text-sm text-muted-foreground">
            {message}
          </p>
          {failed.length > 0 ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                for (const read of failed) registry.refresh(read);
              }}
            >{gt`Retry`}</Button>
          ) : null}
        </div>
      ) : null}
      {histories.length > 0 ? (
        <YearInReview
          key={value}
          histories={histories}
          local={value === "local"}
          complete={!missing}
        />
      ) : null}
    </div>
  );
}

function YearInReview({
  histories,
  local,
  complete,
}: {
  readonly histories: readonly WrappedHistory[];
  readonly local: boolean;
  readonly complete: boolean;
}) {
  const gt = useGT();
  const locale = useLocale();
  const [metric, setMetric] = useState<"prompts" | "activeDays">("prompts");
  const report = buildYearInReview(histories);
  if (!report) {
    return (
      <p role="status" className="py-6 text-center text-muted-foreground">
        {local
          ? gt`No prompts were recorded on this device during this period.`
          : gt`No prompts were recorded during this period.`}
      </p>
    );
  }
  const number = new Intl.NumberFormat(locale);
  const month = new Intl.DateTimeFormat(locale, { month: "short", timeZone: "UTC" });
  const highest = Math.max(...report.months.map((entry) => entry[metric]));
  const metrics = { prompts: gt`Prompts`, activeDays: gt`Active days` };
  const stats = [
    [metrics.prompts, report.count],
    [metrics.activeDays, report.activeDays],
    [gt`Longest streak (days)`, report.longest],
    [gt`Threads`, report.threads],
    [gt`Settled threads`, report.settled],
    [gt`Delegated tasks`, report.tasks],
  ] as const;
  return (
    <div className="space-y-6">
      <dl className="grid grid-cols-2 gap-x-3 gap-y-4 rounded-xl border border-border/60 bg-muted/20 p-4 sm:grid-cols-3">
        {stats.map(([label, value]) => (
          <div key={label} className="flex flex-col-reverse gap-0.5">
            <dt className="text-xs text-muted-foreground">{label}</dt>
            <dd className="text-xl font-semibold tracking-tight tabular-nums">
              {number.format(value)}
            </dd>
          </div>
        ))}
      </dl>
      <figure>
        <figcaption className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-sm font-medium">{gt`Monthly activity`}</span>
          <div className="flex gap-1">
            {(["prompts", "activeDays"] as const).map((key) => (
              <Button
                key={key}
                size="xs"
                variant={key === metric ? "secondary" : "ghost"}
                aria-pressed={metric === key}
                onClick={() => setMetric(key)}
              >
                {metrics[key]}
              </Button>
            ))}
          </div>
        </figcaption>
        <ol
          aria-label={metrics[metric]}
          className="mt-3 grid grid-cols-6 gap-1.5 text-2xs text-muted-foreground sm:grid-cols-12 sm:gap-3"
        >
          {report.months.map((entry) => {
            const count = entry[metric];
            const label = month.format(entry.start);
            return (
              <li key={entry.start} className="flex min-w-0 flex-1 flex-col items-center gap-1">
                <span className="sr-only">
                  {label} {number.format(count)}
                </span>
                <span
                  aria-hidden
                  className="flex h-16 w-full items-end rounded-t bg-muted/45 sm:h-28"
                >
                  {count > 0 ? (
                    <span
                      className="min-h-px w-full rounded-t bg-primary/80"
                      style={{ height: (count / highest) * 100 + "%" }}
                    />
                  ) : null}
                </span>
                <span aria-hidden className="max-w-full truncate">
                  {label}
                </span>
                <span aria-hidden className="max-w-full truncate tabular-nums text-foreground">
                  {number.format(count)}
                </span>
              </li>
            );
          })}
        </ol>
      </figure>
      {report.topModels.length > 0 ? (
        <section data-broadcast-private className="space-y-2">
          <h3 className="text-sm font-medium">{gt`Top models by prompt count`}</h3>
          <ol className="space-y-2">
            {report.topModels.map(({ name, count }) => (
              <li key={name} className="flex items-center gap-3 text-xs">
                <span className="w-2/5 wrap-anywhere">{name}</span>
                <span aria-hidden className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                  <span
                    className="block h-full rounded-full bg-primary/70"
                    style={{ width: (count / report.count) * 100 + "%" }}
                  />
                </span>
                <span className="tabular-nums">{number.format(count)}</span>
              </li>
            ))}
          </ol>
        </section>
      ) : null}
      {report.priced !== null ? (
        <div className="flex flex-wrap justify-between gap-2 text-xs text-muted-foreground">
          <span>{gt`Estimated API cost for priced turns`}</span>
          <span data-broadcast-private className="tabular-nums text-foreground">
            {new Intl.NumberFormat(locale, { style: "currency", currency: "USD" }).format(
              report.priced,
            )}
          </span>
        </div>
      ) : null}
      {complete ? (
        <YearInReviewCard
          prompts={report.count}
          activeDays={report.activeDays}
          longest={report.longest}
          threads={report.threads}
          monthly={report.months.map(({ prompts }) => prompts)}
        />
      ) : null}
      <p className="border-t border-border/50 pt-3 text-2xs leading-relaxed text-muted-foreground">
        {gt`Days start at 6 AM local time. Messages sent less than two seconds apart in a thread count once. Commands and replies to agent questions are excluded.`}
      </p>
    </div>
  );
}
