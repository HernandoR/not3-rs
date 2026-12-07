import { URL_SCHEME } from "./brand.ts";

export function providerAuthReturnUrl(value: string | undefined): string | undefined {
  if (!value) return undefined;
  try {
    const url = new URL(value);
    // Only this app's own origins: the deep-link origin, or the Tauri webview's own origin
    // (`http://tauri.localhost` on Windows). Mirrors `provider_auth_return_url` in src-tauri.
    const desktop =
      (url.protocol === `${URL_SCHEME}:` && url.host === "app") ||
      (url.protocol === "tauri:" && url.host === "localhost") ||
      (url.protocol === "http:" && url.host === "tauri.localhost");
    if (
      url.username ||
      url.password ||
      !desktop ||
      (url.pathname !== "/welcome" &&
        url.pathname !== "/settings" &&
        !url.pathname.startsWith("/settings/"))
    )
      return undefined;
    for (const key of Array.from(url.searchParams.keys())) {
      if (
        url.pathname === "/welcome" ||
        !["machine", "project", "checkout", "environmentId", "instanceId"].includes(key)
      ) {
        url.searchParams.delete(key);
      }
    }
    if (url.pathname !== "/welcome" || !/^#agents:[\w-]+$/u.test(url.hash)) url.hash = "";
    return url.toString();
  } catch {
    return undefined;
  }
}
