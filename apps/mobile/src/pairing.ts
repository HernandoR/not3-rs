import type { Session } from "./types.ts";

// Validate the literal authority before any URL parser can expand abbreviated,
// octal or integer addresses. Match Ferrum's private desktop listeners.
export function validateBaseUrl(input: string): string {
  const match = /^(?:(https?):\/\/)?(\d{1,3}(?:\.\d{1,3}){3})(?::([1-9]\d{0,4}))?\/?$/i.exec(
    input.trim(),
  );
  const invalid = "Enter the private IPv4 address and port shown in Connections.";
  if (!match || Number(match[3]) > 65535) throw new Error(invalid);
  const [, protocol = "http", address, port] = match;
  const parts = address!.split(".").map(Number);
  if (parts.join(".") !== address || parts.some((value) => value > 255)) throw new Error(invalid);
  const [a, b = -1] = parts;
  const allowed =
    a === 10 ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 100 && b >= 64 && b <= 127);
  if (!allowed) throw new Error(invalid);
  return `${protocol.toLowerCase()}://${address}${port ? ":" + port : ""}`;
}

type Request = {
  method: "GET" | "POST";
  headers?: Record<string, string>;
  body?: string;
  signal?: AbortSignal;
};

type Fetch = (
  url: string,
  options: Request & { redirect: "error"; credentials: "omit" },
) => Promise<{ ok: boolean; redirected: boolean; json(): Promise<unknown> }>;

// RN's XHR fetch may follow a redirect before the response is inspected.
// Expo's native URLSession delegate rejects it before sending another request.
const nativeFetch: Fetch = async (url, options) => {
  const { fetch } = await import("expo/fetch");
  return fetch(url, options);
};

export async function requestPrivateJson(
  origin: string,
  path: "/api/auth/websocket-ticket/rpc" | "/.well-known/t3/environment" | "/oauth/token",
  init: Request,
  request: Fetch = nativeFetch,
): Promise<unknown> {
  const url = validateBaseUrl(origin) + path;
  const controller = new AbortController();
  const abort = () => controller.abort();
  if (init.signal?.aborted) throw new Error("The connection was cancelled.");
  init.signal?.addEventListener("abort", abort);
  const timeout = setTimeout(abort, 10_000);
  try {
    const response = await request(url, {
      ...init,
      signal: controller.signal,
      redirect: "error",
      credentials: "omit",
    });
    if (response.redirected || !response.ok) throw new Error();
    return await response.json();
  } catch {
    // Never surface network errors, URLs or reflected credentials from the host.
    if (controller.signal.aborted) throw new Error("The connection timed out or was cancelled.");
    if (path === "/oauth/token")
      throw new Error("Pairing failed. Try a fresh code from the desktop.");
    if (path === "/api/auth/websocket-ticket/rpc")
      throw new Error("Cannot open a session. Check the host or pair again.");
    throw new Error("Cannot reach Not3 Code. Check network access and the desktop address.");
  } finally {
    clearTimeout(timeout);
    init.signal?.removeEventListener("abort", abort);
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function notBlank(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isBearer(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9._~+/-]+=*$/.test(value);
}

export function isSession(value: unknown): value is Session {
  return (
    isRecord(value) &&
    typeof value.baseUrl === "string" &&
    notBlank(value.label) &&
    notBlank(value.environmentId) &&
    isBearer(value.token)
  );
}

export async function pair(
  host: string,
  code: string,
  device?: { fetch: Fetch; isPad: boolean },
): Promise<Session> {
  // Desktop shares /pair#token=... . Never fetch that URL or send the code
  // to a hosted page. Do not accept an ambiguous link plus a second code.
  const link = /^(https?:\/\/[^/?#]+)\/pair[?#]token=([^&#?]+)$/i.exec(host.trim());
  const baseUrl = validateBaseUrl(link?.[1] ?? host);
  let credential = code.trim();
  if (link) {
    if (credential) throw new Error("Use a pairing link or a code, not both.");
    try {
      credential = decodeURIComponent(link[2]!);
    } catch {
      throw new Error("Invalid pairing link.");
    }
  }
  if (!/^[A-Za-z0-9_-]{1,256}$/.test(credential)) throw new Error("Enter a valid pairing code.");

  const descriptor = await requestPrivateJson(
    baseUrl,
    "/.well-known/t3/environment",
    { method: "GET" },
    device?.fetch,
  );
  if (
    !isRecord(descriptor) ||
    !notBlank(descriptor.environmentId) ||
    !notBlank(descriptor.label) ||
    descriptor.orchestrationProtocolVersion !== 2
  )
    throw new Error("This address did not return a compatible Not3 Code environment.");

  const isPad = device?.isPad ?? (await import("./device.ts")).isIPad;
  const form = new URLSearchParams({
    grant_type: "urn:ietf:params:oauth:grant-type:token-exchange",
    subject_token: credential,
    subject_token_type: "urn:t3:params:oauth:token-type:environment-bootstrap",
    requested_token_type: "urn:ietf:params:oauth:token-type:access_token",
    client_label: isPad ? "Not3 Code for iPad" : "Not3 Code for iPhone",
    client_device_type: isPad ? "tablet" : "mobile",
    client_os: "iOS",
  });
  const access = await requestPrivateJson(
    baseUrl,
    "/oauth/token",
    {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: form.toString(),
    },
    device?.fetch,
  );
  if (!isRecord(access) || access.token_type !== "Bearer" || !isBearer(access.access_token))
    throw new Error("The desktop did not return a bearer session.");
  return {
    baseUrl,
    token: access.access_token,
    environmentId: descriptor.environmentId,
    label: descriptor.label,
  };
}
