import {
  clientEvent,
  isFeedbackEvent,
  MAX_FEEDBACK_EVENTS,
  type MobileFeedbackEvent,
} from "@t3tools/shared/feedback";

// One ring per mounted app, cleared on disconnect. No error, session or
// network objects are accepted here, even when an operation fails.
export function createFeedbackLog() {
  const events: string[] = [];
  let connected: boolean | undefined;

  function record(event: MobileFeedbackEvent) {
    const line = clientEvent(event);
    if (!isFeedbackEvent(line, "mobile")) return;
    if (events.length === MAX_FEEDBACK_EVENTS) events.shift();
    events.push(line);
  }

  return {
    record,
    connection(ready: boolean) {
      // Polling the same state repeatedly would crowd out the pairing events.
      if (connected === ready) return;
      connected = ready;
      record(ready ? "INFO connection ready" : "ERROR connection");
    },
    snapshot: () => events.slice(),
    clear() {
      events.length = 0;
      connected = undefined;
    },
  };
}
