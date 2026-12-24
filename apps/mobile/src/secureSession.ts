import { isSession, validateBaseUrl } from "./pairing.ts";
import type { Session } from "./types.ts";

type Keychain = Pick<
  typeof import("expo-secure-store"),
  "WHEN_UNLOCKED_THIS_DEVICE_ONLY" | "getItemAsync" | "setItemAsync" | "deleteItemAsync"
>;

const key = "not3.mobile.session.v1";

function options(store: Keychain) {
  return { keychainAccessible: store.WHEN_UNLOCKED_THIS_DEVICE_ONLY };
}

export async function clearSession(keychain?: Keychain): Promise<void> {
  const store = keychain ?? (await import("expo-secure-store"));
  await store.deleteItemAsync(key, options(store));
}

export async function loadSession(keychain?: Keychain): Promise<Session | null> {
  const store = keychain ?? (await import("expo-secure-store"));
  // Read errors (e.g. a locked device) must not delete a valid session.
  const raw = await store.getItemAsync(key, options(store));
  if (raw === null) return null;
  try {
    const session: unknown = JSON.parse(raw);
    if (isSession(session) && validateBaseUrl(session.baseUrl) === session.baseUrl) return session;
  } catch {
    // Malformed or no longer permitted. Remove it before prompting for pairing.
  }
  await clearSession(store);
  return null;
}

export async function saveSession(session: Session, keychain?: Keychain): Promise<void> {
  if (!isSession(session) || validateBaseUrl(session.baseUrl) !== session.baseUrl) {
    throw new Error("Cannot store an invalid session.");
  }
  const store = keychain ?? (await import("expo-secure-store"));
  await store.setItemAsync(key, JSON.stringify(session), options(store));
}
