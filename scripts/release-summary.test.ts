import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { releaseSummary } from "./release-summary.ts";

NodeTest.test("uses merge titles and direct changes for the offered version only", () => {
  const history = [
    "Prepare v1.2.3-beta.1 prerelease",
    "chore(release): v1.2.3-beta.1",
    "Merge pull request #42 from owner/branch\x1fFix desktop reconnect\n\nDetails",
    "Improve pairing",
    "Improve pairing",
  ].join("\0");
  NodeAssert.deepEqual(releaseSummary("v1.2.3-beta.1", "1.2.3-beta.1", history), {
    version: "1.2.3-beta.1",
    items: ["Fix desktop reconnect", "Improve pairing"],
    totalItems: 2,
  });
  NodeAssert.equal(releaseSummary("v1.2.3-beta.1", "1.2.3", history), null);
  NodeAssert.equal(releaseSummary("v1.2.3", "1.2.3", ""), null);
});

NodeTest.test("bounds the visible items while keeping the full count", () => {
  const history = Array.from({ length: 20 }, (_, index) => `Change ${index}`).join("\0");
  const summary = releaseSummary("v1.2.3", "v1.2.3", history);
  NodeAssert.equal(summary?.items.length, 12);
  NodeAssert.equal(summary?.totalItems, 20);
});
