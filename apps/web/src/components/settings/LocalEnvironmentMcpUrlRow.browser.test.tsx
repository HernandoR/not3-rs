import { PrimaryConnectionTarget } from "@t3tools/client-runtime/connection";
import { EnvironmentId } from "@t3tools/contracts";
import * as Option from "effect/Option";
import { expect, it, vi } from "vite-plus/test";

import { render } from "../../../test/render";
import { LocalEnvironmentMcpUrlRow } from "./SavedEnvironmentRows";

function primaryRow(httpBaseUrl: string) {
  return (
    <LocalEnvironmentMcpUrlRow
      entry={{
        target: new PrimaryConnectionTarget({
          environmentId: EnvironmentId.make("desktop"),
          label: "Desktop",
          httpBaseUrl,
          wsBaseUrl: httpBaseUrl.replace(/^http/, "ws"),
        }),
        profile: Option.none(),
        enabled: true,
      }}
    />
  );
}

it("shows and copies the primary MCP URL using the current loopback port", async () => {
  await using screen = await render(primaryRow("http://127.0.0.1:3781/"));
  await expect.element(screen.getByText("http://127.0.0.1:3781/mcp")).toBeVisible();
  await screen.rerender(primaryRow("http://127.0.0.1:3782/?old=1#fragment"));
  using write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
  await screen.getByRole("button", { name: "Copy MCP URL" }).click();
  await vi.waitFor(() => expect(write).toHaveBeenCalledWith("http://127.0.0.1:3782/mcp"));
});

it("does not offer agent sign-in over a plain HTTP LAN address", async () => {
  await using screen = await render(primaryRow("http://192.168.1.10:3773/"));
  expect(screen.getByRole("button", { name: "Copy MCP URL" }).elements()).toHaveLength(0);
});
