import { useEffect, useState, useSyncExternalStore } from "react";
import { ActivityIndicator, AppState, Keyboard, View } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { createFeedbackLog } from "./feedback";
import { pair } from "./pairing";
import { connect } from "./rpc";
import { clearSession, loadSession, saveSession } from "./secureSession";
import type { Session } from "./types";
import { PairScreen, Workspace } from "./ui";
import { FeedbackSheet } from "./ui/FeedbackSheet";
import { createWorkspace } from "./workspace";

function Connected({
  session,
  disconnect,
  onConnection,
  onFeedback,
}: {
  session: Session;
  disconnect: () => void;
  onConnection: (ready: boolean) => void;
  onFeedback: () => void;
}) {
  const [store] = useState(() => createWorkspace(() => connect(session), onConnection));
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
      onFeedback={onFeedback}
      onDraft={store.setDraft}
      onSend={store.send}
      onApprove={store.approve}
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
  const [feedback] = useState(createFeedbackLog);
  const [preview, setPreview] = useState<string[] | null>(null);

  function openFeedback() {
    Keyboard.dismiss();
    // Later refreshes must never change a draft the user is already reviewing.
    setPreview(feedback.snapshot());
  }

  useEffect(() => {
    let live = true;
    void loadSession()
      .then(
        (saved) => {
          if (live) setSession(saved);
        },
        () => {
          if (live) {
            feedback.record("ERROR Keychain read");
            setError("Cannot access your saved connection. Unlock this device and try again.");
          }
        },
      )
      .finally(() => {
        if (live) setRestoring(false);
      });
    return () => {
      live = false;
    };
  }, [feedback]);

  async function start(host: string, code: string) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await pair(host, code);
      feedback.record("INFO paired");
      try {
        await saveSession(next);
        setSession(next);
      } catch {
        feedback.record("ERROR Keychain save");
        setError("Cannot save this connection in Keychain. Unlock the device and pair again.");
      }
    } catch (cause) {
      feedback.record("ERROR pairing");
      setError(cause instanceof Error ? cause.message : "Unable to pair.");
    } finally {
      setBusy(false);
    }
  }

  async function disconnect() {
    feedback.clear();
    setPreview(null);
    setSession(null);
    setBusy(true);
    try {
      await clearSession();
    } catch {
      feedback.record("ERROR Keychain clear");
      setError("Could not clear Keychain. Revoke this device in desktop Connections.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <SafeAreaProvider>
      {session ? (
        <Connected
          session={session}
          disconnect={() => void disconnect()}
          onConnection={feedback.connection}
          onFeedback={openFeedback}
        />
      ) : restoring ? (
        <View style={{ flex: 1, justifyContent: "center" }}>
          <ActivityIndicator size="large" />
        </View>
      ) : (
        <PairScreen
          busy={busy}
          error={error}
          onPair={(host, code) => void start(host, code)}
          onFeedback={openFeedback}
        />
      )}
      {preview !== null && <FeedbackSheet events={preview} onClose={() => setPreview(null)} />}
    </SafeAreaProvider>
  );
}
