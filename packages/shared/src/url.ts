import { URL_SCHEME } from "./brand.ts";

// `URL.parse` and `URL.canParse` are missing before Safari 17/18, and client code ships unpolyfilled.
export function parseUrl(value: string, base?: string): URL | null {
  try {
    return new URL(value, base);
  } catch {
    return null;
  }
}

/**
 * This app's link scheme (`not3code:`), or T3 Code's (`t3code:`) for the links people paste, each
 * with an optional channel suffix such as `-dev`.
 */
const APP_LINK_PROTOCOL = new RegExp(`^(?:${URL_SCHEME}|t3code)(?:-[a-z]+)?:$`);

export function isAppLinkProtocol(protocol: string): boolean {
  return APP_LINK_PROTOCOL.test(protocol);
}
