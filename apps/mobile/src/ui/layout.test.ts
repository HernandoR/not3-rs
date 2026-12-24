import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { filterThreads, sidebarWidth } from "./layout.ts";

NodeTest.test("compact windows and landscape phones stay single-pane", () => {
  NodeAssert.equal(sidebarWidth(393, 852), null);
  NodeAssert.equal(sidebarWidth(932, 430), null);
  NodeAssert.equal(sidebarWidth(719, 1024), null);
});

NodeTest.test("an iPad sidebar respects both width limits", () => {
  NodeAssert.equal(sidebarWidth(720, 600), 280);
  NodeAssert.equal(sidebarWidth(1024, 768), 328);
  NodeAssert.equal(sidebarWidth(1366, 1024), 380);
});

NodeTest.test("search matches project or thread without changing server order", () => {
  const threads = [
    { id: "a", title: "Updates", project: "Ferrum" },
    { id: "b", title: "Bump Ferrum", project: "Not3" },
  ];
  NodeAssert.equal(filterThreads(threads, " "), threads);
  NodeAssert.deepEqual(filterThreads(threads, " ferruM "), threads);
  NodeAssert.deepEqual(filterThreads(threads, "not3"), [threads[1]]);
  NodeAssert.deepEqual(filterThreads(threads, "unknown"), []);
});
