import { describe, expect, it } from "vite-plus/test";
import { URL_SCHEME } from "./brand.ts";
import { providerAuthReturnUrl } from "./providerAuthReturnUrl.ts";

describe("provider auth return destinations", () => {
  it.each([URL_SCHEME, "t3code-dev"])(
    "returns to %s Welcome and the selected settings instance",
    (scheme) => {
      expect(providerAuthReturnUrl(`${scheme}://app/welcome?code=secret#agents:machine-id`)).toBe(
        `${scheme}://app/welcome#agents:machine-id`,
      );
      expect(
        providerAuthReturnUrl(`${scheme}://app/settings/providers?instanceId=work&code=secret`),
      ).toBe(`${scheme}://app/settings/providers?instanceId=work`);
    },
  );
  it.each(["tauri://localhost", "http://tauri.localhost"])(
    "returns to the desktop app's own page at %s",
    (origin) => {
      expect(
        providerAuthReturnUrl(`${origin}/settings/providers?instanceId=work&code=secret`),
      ).toBe(`${origin}/settings/providers?instanceId=work`);
      expect(providerAuthReturnUrl(`${origin}/welcome#agents:machine-id`)).toBe(
        `${origin}/welcome#agents:machine-id`,
      );
    },
  );
  it.each([
    "tauri://attacker/settings",
    "https://tauri.localhost/settings",
    "http://tauri.localhost.attacker.example/settings",
    "tauri://localhost/threads/x",
    "t3code://attacker/welcome",
    "t3code://app/welcome/../evil",
    "https://attacker.example/welcome",
  ])("rejects %s", (url) => expect(providerAuthReturnUrl(url)).toBeUndefined());
});
