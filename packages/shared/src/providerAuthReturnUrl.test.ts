import { describe, expect, it } from "vite-plus/test";
import { URL_SCHEME } from "./brand.ts";
import { providerAuthReturnUrl } from "./providerAuthReturnUrl.ts";

describe("provider auth return destinations", () => {
  it("returns to Welcome and the selected settings instance over the deep-link origin", () => {
    expect(providerAuthReturnUrl(`${URL_SCHEME}://app/welcome?code=secret#agents:machine-id`)).toBe(
      `${URL_SCHEME}://app/welcome#agents:machine-id`,
    );
    expect(
      providerAuthReturnUrl(`${URL_SCHEME}://app/settings/providers?instanceId=work&code=secret`),
    ).toBe(`${URL_SCHEME}://app/settings/providers?instanceId=work`);
  });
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
    // Upstream's hosted app, its dev scheme, and loopback web servers are not this app.
    "https://app.t3.codes/settings",
    "t3code-dev://app/settings",
    "http://127.0.0.1:3773/welcome",
    "http://localhost:5733/settings",
  ])("rejects %s", (url) => expect(providerAuthReturnUrl(url)).toBeUndefined());
});
