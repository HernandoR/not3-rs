import type { DesktopSshHostKeyPromptRequest } from "@t3tools/contracts";
import { expect, it } from "vite-plus/test";

import "~/index.css";

import { render, stubGlobal } from "../../../test/render";
import { SshHostKeyPromptDialog, startSshHostKeyPromptQueue } from "./SshHostKeyPromptDialog";

const FINGERPRINT = "SHA256:RiMPp5GHmE8CcnuvA8bUB0YsEgnl+3wZC2OopciCfhs";

function stubHostKeyBridge() {
  const listeners: Array<(request: DesktopSshHostKeyPromptRequest) => void> = [];
  const answers: Array<[string, boolean]> = [];
  const bridge = stubGlobal("desktopBridge", {
    onSshHostKeyPrompt: (listener: (request: DesktopSshHostKeyPromptRequest) => void) => {
      listeners.push(listener);
      return () => listeners.splice(listeners.indexOf(listener), 1);
    },
    onSshHostKeyPromptSettled: () => () => undefined,
    resolveSshHostKeyPrompt: async (requestId: string, trust: boolean) => {
      answers.push([requestId, trust]);
    },
  });
  return {
    answers,
    prompt: (requestId: string) => {
      for (const listener of listeners) {
        listener({
          requestId,
          destination: "mewtant",
          keyType: "ED25519",
          fingerprint: FINGERPRINT,
          knownHostsFile: "/Users/me/.ssh/known_hosts",
          expiresAt: "2999-01-01T00:00:00.000Z",
        });
      }
    },
    [Symbol.dispose]: () => bridge[Symbol.dispose](),
  };
}

it("shows the new fingerprint and answers trust, then cancel", async () => {
  using bridge = stubHostKeyBridge();
  const stopQueue = startSshHostKeyPromptQueue();
  using _queue = { [Symbol.dispose]: stopQueue };
  await using screen = await render(<SshHostKeyPromptDialog />);

  bridge.prompt("key-1");
  await expect.element(screen.getByText(FINGERPRINT)).toBeVisible();
  await expect.element(screen.getByText("/Users/me/.ssh/known_hosts")).toBeVisible();
  await screen.getByRole("button", { name: "Trust new key" }).click();
  await expect.element(screen.getByText("SSH host key changed")).not.toBeInTheDocument();

  bridge.prompt("key-2");
  await screen.getByRole("button", { name: "Cancel" }).click();
  await expect.element(screen.getByText("SSH host key changed")).not.toBeInTheDocument();

  expect(bridge.answers).toEqual([
    ["key-1", true],
    ["key-2", false],
  ]);
});
