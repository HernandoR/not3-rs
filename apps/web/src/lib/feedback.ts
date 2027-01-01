import type { DesktopBridge } from "@t3tools/contracts";
import {
  clientEvent,
  isFeedbackEvent,
  MAX_FEEDBACK_EVENTS as MAX_EVENTS,
} from "@t3tools/shared/feedback";

export { buildFeedbackDraft } from "@t3tools/shared/feedback";

const clientEvents: string[] = [];

export function observeFeedbackEvents() {
  const record = (label: "client error" | "unhandled rejection") => {
    if (clientEvents.length === MAX_EVENTS) clientEvents.shift();
    clientEvents.push(clientEvent(`ERROR ${label}`));
  };
  const onError = () => record("client error");
  const onRejection = () => record("unhandled rejection");
  window.addEventListener("error", onError);
  window.addEventListener("unhandledrejection", onRejection);
  return () => {
    window.removeEventListener("error", onError);
    window.removeEventListener("unhandledrejection", onRejection);
  };
}

export async function readFeedbackLog(bridge: DesktopBridge | undefined): Promise<string[]> {
  const combined = [...clientEvents];
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    if (bridge?.feedbackLog) {
      // The native bridge can itself be the failing component during startup.
      const events = await Promise.race([
        bridge.feedbackLog(),
        new Promise<undefined>((resolve) => {
          timer = setTimeout(() => resolve(undefined), 1_500);
        }),
      ]);
      if (Array.isArray(events)) combined.unshift(...events.slice(-MAX_EVENTS));
    }
  } catch {
    // A broken or older bridge must not prevent reporting the problem.
  } finally {
    clearTimeout(timer);
  }
  // Both rings report UTC time of day only. Order by elapsed seconds on a
  // 24-hour clock so a session spanning midnight keeps recent events.
  const now = Math.floor(Date.now() / 1000) % 86_400;
  const age = (line: string) => {
    const seconds =
      Number(line.slice(0, 2)) * 3600 + Number(line.slice(3, 5)) * 60 + Number(line.slice(6, 8));
    return (now - seconds + 86_400) % 86_400;
  };
  return combined
    .filter((line) => isFeedbackEvent(line, "desktop"))
    .sort((a, b) => age(b) - age(a))
    .slice(-MAX_EVENTS);
}

export function feedbackEnvironment() {
  const bridge = window.desktopBridge;
  let platform = navigator.platform;
  try {
    platform = bridge?.getClientPlatform() ?? platform;
  } catch {
    // Use the browser's platform when desktop startup is incomplete.
  }
  return { version: import.meta.env.APP_VERSION, surface: bridge ? "desktop" : "web", platform };
}
