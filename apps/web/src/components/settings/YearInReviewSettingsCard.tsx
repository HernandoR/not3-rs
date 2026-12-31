import { BRAND_NAME } from "@t3tools/shared/brand";
import { useGT, useLocale } from "gt-react";
import { CheckIcon, CopyIcon, DownloadIcon, ImageIcon } from "lucide-react";
import { useRef, useState } from "react";

import { writePngToClipboard } from "../../hooks/useCopyToClipboard";
import { Button } from "../ui/button";
import { REPORT_END, REPORT_START } from "../usage/yearInReview";

// The export receives only counts. Never capture the report DOM, which also
// contains computer labels, prices and model names.
interface CardCounts {
  readonly prompts: number;
  readonly activeDays: number;
  readonly longest: number;
  readonly threads: number;
  readonly monthly: readonly number[];
}

function drawCard(
  canvas: HTMLCanvasElement,
  counts: CardCounts,
  locale: string,
  title: string,
  labels: readonly string[],
) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const dates = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeZone: "UTC" });
  const month = new Intl.DateTimeFormat(locale, { month: "short", timeZone: "UTC" });
  const number = new Intl.NumberFormat(locale);
  const ink = "#f2f8fa";
  const muted = "#b1c4d2";
  const accent = "#78e5cf";
  ctx.fillStyle = "#102333";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.fillStyle = ink;
  ctx.textAlign = "left";
  ctx.font = "700 56px system-ui, sans-serif";
  ctx.fillText(title, 64, 98, 785);
  ctx.fillStyle = muted;
  ctx.font = "400 26px system-ui, sans-serif";
  ctx.fillText(dates.formatRange(REPORT_START, REPORT_END - 1), 64, 148, 1000);
  ctx.textAlign = "right";
  ctx.fillStyle = accent;
  ctx.font = "600 30px system-ui, sans-serif";
  ctx.fillText(BRAND_NAME, 1136, 92, 250);

  const high = Math.max(...counts.monthly, 1);
  ctx.textAlign = "center";
  for (const [index, prompts] of counts.monthly.entries()) {
    const x = 105 + index * 90;
    const height = Math.max(3, (prompts / high) * 200);
    ctx.fillStyle = prompts === 0 ? "#425867" : prompts === high ? accent : "#729abb";
    ctx.beginPath();
    ctx.roundRect(x - 32, 432 - height, 64, height, 7);
    ctx.fill();
    ctx.fillStyle = muted;
    ctx.font = "500 22px system-ui, sans-serif";
    ctx.fillText(month.format(Date.UTC(2026, index, 1)), x, 470, 82);
  }
  ctx.fillStyle = "#425867";
  ctx.fillRect(64, 510, 1072, 2);
  const stats = [counts.prompts, counts.activeDays, counts.longest, counts.threads];
  for (const [i, value] of stats.entries()) {
    const x = 196 + i * 269;
    ctx.font = "700 55px system-ui, sans-serif";
    ctx.fillStyle = i === 0 ? accent : ink;
    ctx.fillText(number.format(value), x, 607, 250);
    ctx.font = "500 23px system-ui, sans-serif";
    ctx.fillStyle = muted;
    ctx.fillText(labels[i]!, x, 655, 248);
  }
}

function png(canvas: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => {
      if (blob && canvas.isConnected) resolve(blob);
      else reject(new Error("PNG unavailable"));
    }, "image/png");
  });
}

async function exportCard(canvas: HTMLCanvasElement, action: "copy" | "save") {
  if (!canvas.getContext("2d")) throw new Error("Canvas unavailable");
  if (action === "save") {
    const href = URL.createObjectURL(await png(canvas));
    try {
      const anchor = document.createElement("a");
      anchor.href = href;
      anchor.download = "2026-in-review.png";
      anchor.click();
    } finally {
      setTimeout(() => URL.revokeObjectURL(href), 0);
    }
    return;
  }
  const desktop = window.desktopBridge;
  if (desktop?.writeClipboardPng) {
    const bytes = new Uint8Array(await (await png(canvas)).arrayBuffer());
    if (canvas.isConnected) await desktop.writeClipboardPng(bytes);
  } else {
    await writePngToClipboard(() => png(canvas));
  }
}

export function YearInReviewCard(counts: CardCounts) {
  const gt = useGT();
  const locale = useLocale();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<"copied" | "copyFailed" | "saveFailed" | null>(null);
  const preview = useRef<HTMLCanvasElement | null>(null);
  const title = gt`2026 in review`;
  const labels = [gt`Prompts`, gt`Active days`, gt`Longest streak (days)`, gt`Threads`];
  const perform = async (action: "copy" | "save") => {
    const canvas = preview.current;
    if (!canvas || busy) return;
    setBusy(true);
    setResult(null);
    try {
      await exportCard(canvas, action);
      if (action === "copy" && preview.current === canvas) setResult("copied");
    } catch {
      if (preview.current === canvas) {
        setResult(action === "copy" ? "copyFailed" : "saveFailed");
      }
    }
    setBusy(false);
  };
  return (
    <section className="space-y-3">
      <Button
        variant="outline"
        size="sm"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
          setResult(null);
        }}
      >
        <ImageIcon aria-hidden />
        {gt`Share card`}
      </Button>
      {open ? (
        <>
          <p className="text-xs text-muted-foreground">
            {gt`Only activity counts appear on the image. Nothing is uploaded.`}
          </p>
          <canvas
            width={1200}
            height={720}
            className="h-auto w-full rounded-xl"
            role="img"
            aria-label={title}
            ref={(canvas) => {
              preview.current = canvas;
              if (canvas) drawCard(canvas, counts, locale, title, labels);
            }}
          />
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={() => void perform("save")}
            >
              <DownloadIcon aria-hidden />
              {gt`Save image`}
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => void perform("copy")}
            >
              {result === "copied" ? <CheckIcon aria-hidden /> : <CopyIcon aria-hidden />}
              {result === "copied" ? gt`Copied` : gt`Copy image`}
            </Button>
          </div>
          {result === "copyFailed" || result === "saveFailed" ? (
            <p role="alert" className="text-xs text-destructive">
              {result === "saveFailed" ? gt`Could not save image` : gt`Could not copy image`}
            </p>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
