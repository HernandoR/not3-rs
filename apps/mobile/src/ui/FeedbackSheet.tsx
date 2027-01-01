import Ionicons from "@expo/vector-icons/Ionicons";
import { buildFeedbackDraft } from "@t3tools/shared/feedback";
import { useState } from "react";
import {
  Linking,
  Modal,
  Pressable,
  ScrollView,
  StyleSheet,
  Switch,
  Text,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import app from "../../app.json";
import { isIPad } from "../device";
import { IconButton, Notice, usePalette } from "./elements";

export function FeedbackButton({ onPress }: { onPress: () => void }) {
  const p = usePalette();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel="Feedback"
      onPress={onPress}
      style={({ pressed }) => [s.link, { opacity: pressed ? 0.55 : 1 }]}
    >
      <Ionicons name="chatbox-ellipses-outline" size={17} color={p.accent} />
      <Text style={[s.label, { color: p.accent }]}>Feedback</Text>
    </Pressable>
  );
}

export function FeedbackSheet({
  events,
  onClose,
}: {
  events: readonly string[];
  onClose: () => void;
}) {
  const p = usePalette();
  const [includeLog, setIncludeLog] = useState(true);
  const [opening, setOpening] = useState(false);
  const [failed, setFailed] = useState(false);
  const draft = buildFeedbackDraft(
    { version: app.expo.version, surface: "mobile", platform: isIPad ? "iPad" : "iPhone" },
    includeLog ? events : null,
  );

  async function openDraft() {
    setOpening(true);
    setFailed(false);
    try {
      await Linking.openURL(draft.href);
    } catch {
      // A system error may echo the complete URL.
      setFailed(true);
    } finally {
      setOpening(false);
    }
  }

  return (
    <Modal
      animationType="slide"
      presentationStyle="pageSheet"
      allowSwipeDismissal
      onRequestClose={onClose}
    >
      <SafeAreaView style={{ flex: 1, backgroundColor: p.grouped }}>
        <View style={s.header}>
          <Text accessibilityRole="header" style={[s.title, { color: p.ink }]}>
            Feedback
          </Text>
          <IconButton name="close" label="Close feedback" onPress={onClose} />
        </View>
        <ScrollView contentContainerStyle={s.content}>
          <Text style={[s.note, { color: p.secondary }]}>
            Opening the draft sends this preview to GitHub and may save it in browser history. You
            can edit it there and decide whether to submit a public issue.
          </Text>
          {events.length > 0 && (
            <View style={[s.option, { backgroundColor: p.canvas }]}>
              <View style={{ flex: 1, gap: 4 }}>
                <Text style={[s.label, { color: p.ink }]}>Include session log</Text>
                <Text style={{ color: p.secondary }}>Times, levels and categories only</Text>
              </View>
              <Switch
                accessibilityLabel="Include session log"
                value={includeLog}
                onValueChange={setIncludeLog}
                disabled={opening}
              />
            </View>
          )}
          <Text accessibilityRole="header" style={[s.label, { color: p.ink }]}>
            Preview issue body
          </Text>
          <Text selectable style={[s.body, { color: p.ink, backgroundColor: p.canvas }]}>
            {draft.body}
          </Text>
          {failed && <Notice message="Unable to open GitHub. Please try again." />}
          <Pressable
            accessibilityRole="link"
            accessibilityLabel="Open issue draft on GitHub"
            accessibilityState={{ busy: opening, disabled: opening }}
            disabled={opening}
            onPress={() => void openDraft()}
            style={({ pressed }) => [
              s.action,
              { backgroundColor: p.accent, opacity: pressed || opening ? 0.55 : 1 },
            ]}
          >
            <Text style={[s.label, { color: p.onAccent }]}>Open issue draft on GitHub</Text>
            <Ionicons name="open-outline" size={18} color={p.onAccent} />
          </Pressable>
        </ScrollView>
      </SafeAreaView>
    </Modal>
  );
}

const s = StyleSheet.create({
  link: {
    flexDirection: "row",
    gap: 6,
    alignItems: "center",
    justifyContent: "center",
    minHeight: 44,
  },
  label: { fontSize: 16, fontWeight: "600", flexShrink: 1 },
  header: {
    flexDirection: "row",
    alignItems: "center",
    paddingStart: 20,
    paddingEnd: 8,
    paddingTop: 8,
  },
  title: { fontSize: 22, fontWeight: "700", flex: 1 },
  content: { padding: 20, gap: 14, maxWidth: 680, width: "100%", alignSelf: "center" },
  note: { fontSize: 16 },
  option: { flexDirection: "row", alignItems: "center", gap: 12, padding: 14, borderRadius: 14 },
  body: { padding: 14, fontFamily: "Menlo", fontSize: 13, borderRadius: 14 },
  action: {
    flexDirection: "row",
    justifyContent: "center",
    alignItems: "center",
    gap: 8,
    minHeight: 52,
    padding: 12,
    borderRadius: 16,
  },
});
