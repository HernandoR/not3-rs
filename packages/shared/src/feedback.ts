import { BRAND_NAME, REPOSITORY_URL } from "./brand.ts";

// A draft URL can appear in browser history before the user submits anything.
// Keep a closed vocabulary on both sides of the bridge. Never put a raw
// exception, user agent, path, URL, or server-provided label in the query.
const TIME = /^(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\dZ /;
const CLIENT_EVENT =
  /^(?:ERROR|WARN|INFO) (?:database busy|database migration|server timeout|connection refused|permission denied|server panic|MCP|provider|server|server starting|server ready|server blocked|server crashed|server failed|server stopping|server stopped|remote connection|updates|database preflight|preview|server startup|desktop|client error|unhandled rejection|startup failed)$/;
const MOBILE_EVENTS = [
  "INFO paired",
  "ERROR pairing",
  "INFO connection ready",
  "ERROR connection",
  "ERROR Keychain read",
  "ERROR Keychain save",
  "ERROR Keychain clear",
] as const;
export type MobileFeedbackEvent = (typeof MOBILE_EVENTS)[number];
export const MAX_FEEDBACK_EVENTS = 32;
const MAX_URL_LENGTH = 1900;

export function isFeedbackEvent(
  line: unknown,
  surface: "desktop" | "web" | "mobile",
): line is string {
  if (typeof line !== "string" || !TIME.test(line)) return false;
  const event = line.slice(10);
  return surface === "mobile"
    ? MOBILE_EVENTS.some((entry) => entry === event)
    : CLIENT_EVENT.test(event);
}

export function clientEvent(
  event:
    | MobileFeedbackEvent
    | "ERROR client error"
    | "ERROR unhandled rejection"
    | "ERROR startup failed",
) {
  // @effect-diagnostics-next-line globalDate:off -- synchronous UTC log shared by the boot error page and Hermes, before any runtime starts.
  return `${new Date().toISOString().slice(11, 19)}Z ${event}`;
}

// Match URLSearchParams byte for byte, including spaces and parentheses.
// React Native's URL implementation may not expose searchParams on Hermes.
function formValue(text: string) {
  return encodeURIComponent(text)
    .replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
    .replace(/%20/g, "+");
}

function platformName(platform: string) {
  if (/^(mac|darwin)/i.test(platform)) return "macOS";
  if (/^win/i.test(platform)) return "Windows";
  if (/^linux/i.test(platform)) return "Linux";
  if (/^i(phone|pad|pod)/i.test(platform)) return "iOS";
  if (/^android/i.test(platform)) return "Android";
  return "unknown";
}

export function buildFeedbackDraft(
  environment: { readonly version: string; readonly surface: string; readonly platform: string },
  // null is an explicit opt-out, including the automatic startup event.
  events: readonly string[] | null,
  startupFailed = false,
) {
  const version =
    /^\d{1,6}\.\d{1,6}\.\d{1,6}(?:-(?:alpha|beta|rc|preview|nightly|dev)(?:\.\d{1,12}){0,3})?$/.test(
      environment.version,
    )
      ? environment.version
      : "unknown";
  const surface =
    environment.surface === "desktop" || environment.surface === "mobile"
      ? environment.surface
      : "web";
  const failed = startupFailed && surface !== "mobile";
  const logs = (events ?? [])
    .filter((line) => isFeedbackEvent(line, surface))
    .slice(failed ? 1 - MAX_FEEDBACK_EVENTS : -MAX_FEEDBACK_EVENTS);
  const title = failed ? `title=${formValue(`${BRAND_NAME} failed to start`)}&` : "";
  if (failed && events !== null) logs.push(clientEvent("ERROR startup failed"));
  const description = [
    "## What happened?",
    failed ? `${BRAND_NAME} failed to start.\n` : "",
    "## Steps to reproduce",
    "1. ",
    "",
    "## What did you expect?",
    "",
    "## Environment",
    `- ${BRAND_NAME} ${version} (${surface})`,
    `- OS: ${platformName(environment.platform)}`,
  ].join("\n");
  // Drop whole entries, starting with the oldest. A clipped percent escape
  // would produce an invalid URL, and a clipped log could mislead the reader.
  for (;;) {
    const body = logs.length
      ? [description, "", "## Session log (UTC, categories only)", "```text", ...logs, "```"].join(
          "\n",
        )
      : description;
    const href = `${REPOSITORY_URL}/issues/new?${title}body=${formValue(body)}`;
    if (href.length <= MAX_URL_LENGTH || logs.length === 0) return { href, body };
    logs.shift();
  }
}
