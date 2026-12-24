import { useEffect, useState, useSyncExternalStore } from "react";
import { ActivityIndicator, AppState, View } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { pair } from "./pairing";
import { connect } from "./rpc";
import { clearSession, loadSession, saveSession } from "./secureSession";
import type { Session } from "./types";
import { PairScreen, Workspace } from "./ui";
import { createWorkspace } from "./workspace";

function Connected({ session, disconnect }: { session: Session; disconnect: () => void }) {
  const [store] = useState(() => createWorkspace(() => connect(session)));
  const snapshot = useSyncExternalStore(store.subscribe, store.getSnapshot);
  useEffect(() => {
    const sync = (status: string) => {
      if (status === "active") store.resume();
      if (status === "background") store.pause();
    };
    const subscription = AppState.addEventListener("change", sync);
    sync(AppState.currentState ?? "active");
    return () => {
      subscription.remove();
      store.pause();
    };
  }, [store]);

  return (
    <Workspace
      {...snapshot}
      session={session}
      onSelect={store.select}
      onRefresh={store.refresh}
      onSend={store.send}
      onApprove={(id, allow) => void store.approve(id, allow)}
      onDisconnect={() => {
        store.pause();
        disconnect();
      }}
    />
  );
}

export default function App() {
  const [session, setSession] = useState<Session | null>(null);
  const [restoring, setRestoring] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void loadSession()
      .then(
        (saved) => {
          if (live) setSession(saved);
        },
        () => {
          if (live)
            setError("Cannot access your saved connection. Unlock this device and try again.");
        },
      )
      .finally(() => {
        if (live) setRestoring(false);
      });
    return () => {
      live = false;
    };
  }, []);

  async function start(host: string, code: string) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await pair(host, code);
      try {
        await saveSession(next);
        setSession(next);
      } catch {
        setError("Cannot save this connection in Keychain. Unlock the device and pair again.");
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Unable to pair.");
    } finally {
      setBusy(false);
    }
  }

  async function disconnect() {
    setSession(null);
    setBusy(true);
    try {
      await clearSession();
    } catch {
      setError("Could not clear Keychain. Revoke this device in desktop Connections.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <SafeAreaProvider>
      {session ? (
        <Connected session={session} disconnect={() => void disconnect()} />
      ) : restoring ? (
        <View style={{ flex: 1, justifyContent: "center" }}>
          <ActivityIndicator size="large" />
        </View>
      ) : (
        <PairScreen busy={busy} error={error} onPair={(host, code) => void start(host, code)} />
      )}
    </SafeAreaProvider>
  );
}
