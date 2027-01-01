import type { DesktopBridge, DesktopUpdateState } from "@t3tools/contracts";
import { CLI_RELEASES_PAGE_URL } from "@t3tools/shared/cliRelease";
import { BRAND_NAME } from "@t3tools/shared/brand";
import { buildFeedbackDraft, readFeedbackLog } from "./feedback";

const DOWNLOAD_URL = `${CLI_RELEASES_PAGE_URL}/latest`;
const LAST_FAILURE_KEY = "t3code:boot-failed-at";
const REPEAT_FAILURE_MS = 5 * 60_000;
const MAX_CAUSES = 3;
const MAX_ERROR_CHARS = 6_000;
const OPEN_LINK_FAILED = "Unable to open link.";
const COPY_BLOCKED = "Copy was blocked. The text is selected so you can copy it manually.";
const UPDATE_DOWNLOAD_FAILED = "The update download failed. Try Download update again.";
const UPDATE_INSTALL_FAILED = "The update install failed. Try Restart to update again.";

/** The update button only appears when the desktop updater has a newer build to offer. */
function updateActionFor(state: DesktopUpdateState | null | undefined) {
  switch (state?.status) {
    case "available":
      return { kind: "download" } as const;
    case "downloading":
      return { kind: "downloading", percent: Math.round(state.downloadPercent ?? 0) } as const;
    case "downloaded":
      return { kind: "install" } as const;
    default:
      return null;
  }
}

function safeString(value: unknown) {
  try {
    return String(value);
  } catch {
    return "";
  }
}

function describeOne(value: unknown) {
  if (value instanceof Error) {
    const header = value.message ? `${value.name}: ${value.message}` : value.name;
    // V8 stacks start with the header; Safari and Firefox stacks do not.
    const stack = typeof value.stack === "string" ? value.stack : "";
    return stack === header || stack.startsWith(`${header}\n`)
      ? stack
      : [header, stack].filter(Boolean).join("\n");
  }
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value) ?? safeString(value);
  } catch {
    return safeString(value);
  }
}

// This runs before React loads. Keep the key prefixes in sync with useBroadcastMode and
// secretRequest without importing either UI graph into the startup error handler.
const KNOWN_KEY =
  /\b(?:sk[-_]|rk_(?:live|test)_|gh[pousr]_|github_pat_|glpat-|xox[baprs]-|AIza|A[KS]IA|npm_|hf_|gsk_|xai-|pplx-|r8_|lin_api_|SG\.)[\w.-]{6,}/giu;
const JWT = /\beyJ[\w-]+\.[\w-]+\.[\w-]+/gu;
const PRIVATE_KEY =
  /-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]{0,40}PRIVATE KEY-----|$)/gu;
// Discard the rest of a credential line. Cookie lists, headers and quoted values may contain
// spaces, commas and escapes. Stack frames and chained causes start on their own lines.
const CREDENTIAL_FIELD =
  /(^|[^\w/.-])([\w.-]{0,64}(?:auth(?:orization|entication)?|token|secret|(?:api|access|private|secret|auth|session)[-_]?key|password|passwd|passphrase|credentials?|cookie|wsTicket|dpop|session[-_]?id))\\?["']?[ \t]*[:=][^\r\n]*/gimu;

function redact(text: string) {
  return (
    text
      .replace(PRIVATE_KEY, "[redacted]")
      // Hosts can identify private machines. Drop the whole authority, including userinfo.
      .replace(/\b[a-z][\w+.-]{0,31}:\/\/[^\s/?#"]+/giu, "")
      .replace(/(^|[\s"'(=])\/\/[^\s/?#"]+/gmu, "$1")
      .replace(/(^|[\s"'(=])[\w.%+-]{1,96}:[^@\s/]+@[^\s/?#"]+/gmu, "$1")
      // A stack frame may have a line and column after its URL's query or fragment.
      .replace(/[?#]\S+/gu, (part) => /(?::\d{1,9}){1,2}[)"']?$/u.exec(part)?.[0] ?? "")
      .replace(CREDENTIAL_FIELD, "$1$2: [redacted]")
      .replace(/--[\w-]{0,48}(?:token|password|secret|api[-_]?key)[ \t]+[^\r\n]*/giu, "[redacted]")
      .replace(/\b(?:Bearer|Basic)[ \t]+[^\r\n]*/giu, "[redacted]")
      .replace(KNOWN_KEY, "[redacted]")
      .replace(JWT, "[redacted]")
  );
}

export interface BootErrorEnvironment {
  readonly version: string;
  readonly channel: string;
  readonly surface: "desktop" | "web";
  readonly platform: string;
  readonly userAgent: string;
  readonly time: string;
}

/** Plain text that is shown and copied as-is, so users see exactly what they share. */
export function buildErrorReport(error: unknown, environment: BootErrorEnvironment) {
  const parts: Array<string> = [];
  const seen = new Set<unknown>();
  let current = error;
  while (current != null && !seen.has(current) && parts.length <= MAX_CAUSES) {
    seen.add(current);
    const text = describeOne(current);
    parts.push(parts.length === 0 ? text : `Caused by: ${text}`);
    current = current instanceof Error ? current.cause : undefined;
  }
  let details = redact(parts.join("\n") || "(no error message)");
  if (details.length > MAX_ERROR_CHARS) {
    let end = MAX_ERROR_CHARS;
    const last = details.charCodeAt(end - 1);
    if (last >= 0xd800 && last <= 0xdbff) end -= 1;
    details = `${details.slice(0, end)}\n[truncated]`;
  }
  const metadata = [
    `Version: ${environment.version}`,
    `Channel: ${environment.channel}`,
    `Surface: ${environment.surface}`,
    `Platform: ${environment.platform}`,
    `User agent: ${environment.userAgent}`,
    `Time: ${environment.time}`,
  ].join("\n");
  return `${details}\n\n${redact(metadata)}`;
}

function clientPlatform(bridge: DesktopBridge | undefined) {
  try {
    return bridge?.getClientPlatform() ?? navigator.platform;
  } catch {
    return navigator.platform;
  }
}

function readEnvironment(bridge: DesktopBridge | undefined): BootErrorEnvironment {
  const version = import.meta.env.APP_VERSION;
  return {
    version,
    channel:
      import.meta.env.VITE_RELEASE_CHANNEL || /-(nightly|preview)\./.exec(version)?.[1] || "stable",
    surface: bridge ? "desktop" : "web",
    platform: clientPlatform(bridge),
    userAgent: navigator.userAgent,
    time: new Date().toISOString(),
  };
}

/** Opens More options by default when startup already failed in this tab a moment ago. */
function isRepeatFailure(now: number) {
  try {
    const previous = Number(sessionStorage.getItem(LAST_FAILURE_KEY));
    sessionStorage.setItem(LAST_FAILURE_KEY, String(now));
    return now - previous < REPEAT_FAILURE_MS;
  } catch {
    return false;
  }
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  children: ReadonlyArray<Node | string> = [],
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function selectContents(target: HTMLElement) {
  const range = document.createRange();
  range.selectNodeContents(target);
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

function copySelection() {
  try {
    return document.execCommand("copy");
  } catch {
    return false;
  }
}

/** Plain http has no Clipboard API, but the legacy copy command still works on a selection. */
function copyText(target: HTMLElement, onCopied: () => void, onBlocked: (hint: string) => void) {
  const fallback = () => {
    selectContents(target);
    if (copySelection()) return onCopied();
    onBlocked(
      /Mac|iPhone|iPad/.test(navigator.platform) ? "Press ⌘C to copy" : "Press Ctrl+C to copy",
    );
  };
  const clipboard = window.isSecureContext ? navigator.clipboard : undefined;
  if (typeof clipboard?.writeText !== "function") return fallback();
  clipboard.writeText(target.textContent ?? "").then(onCopied, fallback);
}

function mountUpdateButton(
  bridge: DesktopBridge,
  button: HTMLButtonElement,
  note: HTMLParagraphElement,
  announce: (text: string) => void,
) {
  let action: ReturnType<typeof updateActionFor> = null;
  const render = (state: DesktopUpdateState) => {
    action = updateActionFor(state);
    button.hidden = action === null;
    // aria-disabled keeps keyboard focus on the button while the download runs.
    button.setAttribute("aria-disabled", String(action?.kind === "downloading"));
    if (action?.kind === "download") button.textContent = "Download update";
    if (action?.kind === "downloading")
      button.textContent = `Downloading update (${action.percent}%)`;
    if (action?.kind === "install") button.textContent = "Restart to update";
    const failure = !action
      ? ""
      : state.errorContext === "download"
        ? UPDATE_DOWNLOAD_FAILED
        : state.errorContext === "install"
          ? UPDATE_INSTALL_FAILED
          : "";
    if (failure === note.textContent) return;
    note.textContent = failure;
    note.hidden = !failure;
    if (failure) announce(failure);
  };
  button.addEventListener("click", () => {
    const run =
      action?.kind === "install"
        ? bridge.installUpdate()
        : action?.kind === "download"
          ? bridge.downloadUpdate()
          : undefined;
    run?.then(
      (result) => render(result.state),
      (error: unknown) =>
        console.warn(`Could not update ${BRAND_NAME}.`, redact(safeString(error))),
    );
  });
  // A pushed state is newer than the initial read, so the read must not overwrite it.
  let pushed = false;
  try {
    bridge.onUpdateState((state) => {
      pushed = true;
      render(state);
    });
    bridge.getUpdateState().then(
      (state) => pushed || render(state),
      (error: unknown) =>
        console.warn("Could not read the desktop update state.", redact(safeString(error))),
    );
  } catch (error) {
    console.warn("Could not read the desktop update state.", redact(safeString(error)));
  }
}

export function showBootError(error: unknown) {
  const bridge = window.desktopBridge;
  const environment = readEnvironment(bridge);
  let report = "(no error message)";
  try {
    report = buildErrorReport(error, environment);
  } catch {
    // Even describing an exception can throw. Never pass a raw error object to the console.
  }
  console.error(`${BRAND_NAME} failed to start.`, report);
  const bootShell = document.getElementById("boot-shell");
  if (!bootShell) return;

  const offline = !bridge && navigator.onLine === false;

  const status = element("span", { className: "boot-error-sr" });
  status.setAttribute("aria-live", "polite");
  // Clearing first makes screen readers announce a repeated message.
  let announcement: ReturnType<typeof setTimeout> | undefined;
  const announce = (text: string) => {
    clearTimeout(announcement);
    status.textContent = "";
    announcement = setTimeout(() => (status.textContent = text), 100);
  };

  const message = element("div", {}, [
    element("h1", { textContent: `${BRAND_NAME} failed to start` }),
    element("p", {
      textContent: offline
        ? "This browser appears to be offline. Check the connection, then reload."
        : "We are not sure why. Try a reload first.",
    }),
  ]);
  message.setAttribute("role", "alert");

  const reload = element("button", {
    id: "boot-error-reload",
    type: "button",
    textContent: "Reload",
  });
  reload.addEventListener("click", () => window.location.reload());
  const update = element("button", { id: "boot-error-update", type: "button", hidden: true });
  const updateNote = element("p", { id: "boot-error-update-note", hidden: true });
  if (bridge) mountUpdateButton(bridge, update, updateNote, announce);

  const details = element("pre", { id: "boot-error-details", tabIndex: 0, textContent: report });
  const copyDetails = element("button", { type: "button", textContent: "Copy error details" });
  copyDetails.addEventListener("click", () =>
    copyText(
      details,
      () => {
        copyDetails.textContent = "Copied";
        // oxlint-disable-next-line t3code/no-untranslated-copy -- boot failure page renders before the i18n runtime loads
        announce("Copied to clipboard.");
      },
      (hint) => {
        copyDetails.textContent = hint;
        announce(COPY_BLOCKED);
      },
    ),
  );

  const link = (href: string, textContent: string) =>
    element("a", { href, textContent, target: "_blank", rel: "noreferrer" });
  const includeLog = element("input", { type: "checkbox", checked: true });
  const preview = element("pre", { id: "boot-error-preview", tabIndex: 0 });
  // Keep the draft usable even when the bridge is what failed to start.
  // The (possibly sensitive) local error report is never passed to this builder.
  let draft = buildFeedbackDraft(environment, [], true);
  const issueLink = link(draft.href, "Open issue draft on GitHub");
  const renderDraft = () => {
    const selected = includeLog.checked ? draft : buildFeedbackDraft(environment, null, true);
    issueLink.href = selected.href;
    preview.textContent = selected.body;
  };
  renderDraft();
  includeLog.addEventListener("change", renderDraft);
  if (bridge) {
    preview.setAttribute("aria-busy", "true");
    void readFeedbackLog(bridge).then((events) => {
      draft = buildFeedbackDraft(environment, events, true);
      renderDraft();
      preview.removeAttribute("aria-busy");
    });
    issueLink.addEventListener("click", (event) => {
      event.preventDefault();
      void bridge.openExternal(issueLink.href).then(
        (opened) => {
          if (!opened) announce(OPEN_LINK_FAILED);
        },
        () => announce(OPEN_LINK_FAILED),
      );
    });
  }
  const nightly = environment.channel === "nightly";

  const more = element("details", { open: isRepeatFailure(Date.now()) }, [
    element("summary", { textContent: "More options if it keeps failing" }),
    ...(bridge
      ? [
          link(
            nightly ? `${DOWNLOAD_URL}?channel=nightly` : DOWNLOAD_URL,
            nightly
              ? "Download and reinstall the latest nightly build"
              : `Download and reinstall ${BRAND_NAME}`,
          ),
        ]
      : []),
    element("div", {}, [
      details,
      element("p", {
        textContent: "Details may include local file paths and names. Check before sharing.",
      }),
      element("p", {
        textContent:
          "Opening the link sends the preview to GitHub and may save it in browser history. The issue becomes public only when you submit it.",
      }),
      element("div", { id: "boot-error-report" }, [copyDetails, issueLink]),
      element("label", {}, [
        includeLog,
        " Include session log (times, levels and categories only)",
      ]),
      element("details", { id: "boot-error-draft" }, [
        element("summary", { textContent: "Preview issue body" }),
        preview,
      ]),
    ]),
  ]);

  bootShell.replaceChildren(
    element("div", { id: "boot-error" }, [
      message,
      element("div", { id: "boot-error-actions" }, [reload, update]),
      updateNote,
      more,
      status,
    ]),
  );
}
