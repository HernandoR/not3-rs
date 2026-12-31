import { createMemoryHistory } from "@tanstack/react-router";
import { WS_METHODS, WrappedReadError, type WrappedHistory } from "@t3tools/contracts";
import { DEFAULT_CLIENT_SETTINGS } from "@t3tools/contracts/settings";
import type * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import { expect, it, vi } from "vite-plus/test";
import { page, userEvent } from "vite-plus/test/browser";
import { AppRoot } from "~/AppRoot";
import "~/index.css";
import { __setClientSettingsForTests } from "~/hooks/useSettings";
import { getRouter } from "~/router";
import { answerRpc, installFakeEnvironment, type FakeDriver } from "../../../test/fakeEnvironment";
import { render } from "../../../test/render";

vi.mock(
  "../../../../../packages/client-runtime/src/connection/driver.ts",
  async (importOriginal) => {
    const [actual, { fakeDriver }, Layer] = await Promise.all([
      importOriginal<{ readonly ConnectionDriver: Context.Key<unknown, FakeDriver> }>(),
      import("../../../test/fakeEnvironment"),
      import("effect/Layer"),
    ]);
    return { ...actual, layer: Layer.succeed(actual.ConnectionDriver, fakeDriver) };
  },
);

const sample: WrappedHistory = {
  threads: ["thread-a"],
  models: [{ name: "Public model", family: "codex" }],
  prompts: [
    { t: 0, at: Date.UTC(2026, 6, 16, 16), m: 0, f: "codex" },
    { t: 0, at: Date.UTC(2026, 6, 16, 16, 1), m: 0, f: "codex" },
  ],
  turns: [],
  settled: [],
  tasks: [],
  spend: { since: Date.UTC(2026, 6, 16), items: [{ t: 0, usd: 12.45 }] },
};

async function openGeneralSettings() {
  __setClientSettingsForTests({
    ...DEFAULT_CLIENT_SETTINGS,
    onboardingCompletedAt: "2026-01-01T00:00:00.000Z",
  });
  const router = getRouter(createMemoryHistory({ initialEntries: ["/settings/general"] }));
  await router.load();
  return render(<AppRoot router={router} />, { router: false });
}

it("does not ask an older server for a report", async () => {
  await page.viewport(1240, 900);
  using _environment = installFakeEnvironment([]);
  const request = vi.fn(() => Effect.succeed(sample));
  using _rpc = answerRpc(WS_METHODS.serverGetWrappedHistory, request);
  await using _app = await openGeneralSettings();
  await userEvent.click(page.getByRole("button", { name: "View report" }));
  await expect
    .element(page.getByText("Update your local server to view this report."))
    .toBeVisible();
  expect(request).not.toHaveBeenCalled();
});

it("explains an empty local history on a narrow screen", async () => {
  await page.viewport(390, 844);
  using _environment = installFakeEnvironment([], { wrappedHistory: true });
  using _rpc = answerRpc(WS_METHODS.serverGetWrappedHistory, () =>
    Effect.succeed({ ...sample, prompts: [] }),
  );
  await using _app = await openGeneralSettings();
  await userEvent.click(page.getByRole("button", { name: "View report" }));
  await expect
    .element(page.getByText("No prompts were recorded on this device during this period."))
    .toBeVisible();
});

it("retries a read error without displaying backend details", async () => {
  await page.viewport(1240, 900);
  using _environment = installFakeEnvironment([], { wrappedHistory: true });
  let fail = true;
  const request = vi.fn(() =>
    fail
      ? Effect.fail(new WrappedReadError({ cause: "private-server-details" }))
      : Effect.succeed(sample),
  );
  using _rpc = answerRpc(WS_METHODS.serverGetWrappedHistory, request);
  await using _app = await openGeneralSettings();
  await userEvent.click(page.getByRole("button", { name: "View report" }));
  await expect.element(page.getByText("Could not load the annual report.")).toBeVisible();
  expect(document.body.textContent).not.toContain("private-server-details");
  fail = false;
  await userEvent.click(page.getByRole("button", { name: "Retry", exact: true }));
  await expect.element(page.getByText("Public model")).toBeVisible();
});

it("requests the local report only on demand and switches from monthly prompts to active days", async () => {
  await page.viewport(1240, 900);
  using _environment = installFakeEnvironment([], { wrappedHistory: true });
  const request = vi.fn(() => Effect.succeed(sample));
  using _rpc = answerRpc(WS_METHODS.serverGetWrappedHistory, request);
  await using _app = await openGeneralSettings();
  const button = page.getByRole("button", { name: "View report" });
  await expect.element(button).toBeVisible();
  expect(request).not.toHaveBeenCalled();
  await userEvent.click(button);
  const report = page.getByRole("dialog", { name: "2026 in review" });
  await expect.element(report.getByText("Public model")).toBeVisible();
  expect(request).toHaveBeenCalledOnce();
  await expect.element(report.getByText("$12.45")).toBeVisible();
  await expect
    .element(report.getByRole("list", { name: "Prompts" }).getByText("Jul 2", { exact: true }))
    .toBeInTheDocument();
  await userEvent.click(report.getByRole("button", { name: "Active days" }));
  await expect
    .element(report.getByRole("list", { name: "Active days" }).getByText("Jul 1", { exact: true }))
    .toBeInTheDocument();
  await userEvent.keyboard("{Escape}");
  await expect.element(report).not.toBeInTheDocument();
});
