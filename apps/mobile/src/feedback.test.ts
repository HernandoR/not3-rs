import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { buildFeedbackDraft, isFeedbackEvent } from "@t3tools/shared/feedback";
import app from "../app.json" with { type: "json" };
import { createFeedbackLog } from "./feedback.ts";

const environment = { version: app.expo.version, surface: "mobile", platform: "iPad" };
const issues = "https://github.com/HernandoR/not3-rs/issues/new";
const event = "00:59:31Z ERROR Keychain read";

NodeTest.test("the iOS URL contains exactly the preview, even without URL.searchParams", (t) => {
  const unavailable = t.mock.getter(URL.prototype, "searchParams", () => {
    throw new Error("searchParams unavailable");
  });
  const draft = buildFeedbackDraft(environment, [event]);
  unavailable.mock.restore();

  const expected = new URL(issues);
  expected.searchParams.set("body", draft.body);
  NodeAssert.equal(draft.href, expected.href);
  NodeAssert.ok(draft.body.includes(`Not3 Code ${app.expo.version} (mobile)`));
  NodeAssert.match(draft.body, /OS: iOS/);
  NodeAssert.ok(draft.body.includes(event));
  NodeAssert.deepEqual(buildFeedbackDraft({ ...environment, platform: "iPhone" }, [event]), draft);
});

NodeTest.test("opting out removes the entire session log from both the preview and URL", () => {
  const draft = buildFeedbackDraft(environment, null);
  NodeAssert.deepEqual(draft, buildFeedbackDraft(environment, []));
  NodeAssert.doesNotMatch(draft.body, /Session log|Keychain/);
  NodeAssert.equal(new URL(draft.href).searchParams.get("body"), draft.body);
});

NodeTest.test("mobile accepts only fixed pairing, connection and Keychain events", () => {
  const untrusted = [
    "12:10:00Z ERROR pairing 123456",
    "12:10:00Z ERROR connection http://192.168.0.2:3773/pair#token=secret",
    "12:10:00Z ERROR Keychain save\nBearer secret",
    "12:10:00Z ERROR Keychain read&title=secret",
    "12:10:00Z ERROR server",
    "12:10:00Z INFO Keychain read",
    "24:00:00Z ERROR connection",
  ];
  NodeAssert.deepEqual(
    buildFeedbackDraft(environment, untrusted),
    buildFeedbackDraft(environment, null),
  );
  NodeAssert.equal(isFeedbackEvent(event, "desktop"), false);
  NodeAssert.equal(isFeedbackEvent(event, "web"), false);
  NodeAssert.equal(isFeedbackEvent(new Error("private error"), "mobile"), false);
});

NodeTest.test("a preview stays frozen during refresh, and disconnect clears the session", () => {
  const log = createFeedbackLog();
  log.record("INFO paired");
  log.connection(true);
  const preview = log.snapshot();
  log.connection(false);
  log.connection(false);
  log.connection(true);
  NodeAssert.equal(log.snapshot().length, 4);
  NodeAssert.equal(preview.length, 2);
  NodeAssert.ok(preview.every((entry) => isFeedbackEvent(entry, "mobile")));
  NodeAssert.deepEqual(createFeedbackLog().snapshot(), []);
  log.clear();
  NodeAssert.deepEqual(log.snapshot(), []);
  log.connection(true);
  NodeAssert.equal(log.snapshot().length, 1);
});

NodeTest.test("the ring and draft keep only recent whole events within the URL limit", () => {
  const log = createFeedbackLog();
  log.record("ERROR pairing");
  for (let i = 0; i < 64; i++) log.record("ERROR Keychain clear");
  log.record("ERROR Keychain save");
  const events = log.snapshot();
  NodeAssert.equal(events.length, 32);
  NodeAssert.ok(events.every((entry) => entry.includes("Keychain")));
  const draft = buildFeedbackDraft(environment, events);
  NodeAssert.ok(draft.href.length <= 1900);
  NodeAssert.equal(new URL(draft.href).searchParams.get("body"), draft.body);
  NodeAssert.ok(draft.body.includes(events.at(-1)!));
});

NodeTest.test("desktop startup links preserve browser form encoding and title order", () => {
  const draft = buildFeedbackDraft(
    { ...environment, surface: "desktop", platform: "darwin" },
    null,
    true,
  );
  const url = new URL(issues);
  url.searchParams.set("title", "Not3 Code failed to start");
  url.searchParams.set("body", draft.body);
  NodeAssert.equal(draft.href, url.href);
});
