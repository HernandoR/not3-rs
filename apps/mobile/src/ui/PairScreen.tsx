import Ionicons from "@expo/vector-icons/Ionicons";
import { BRAND_NAME } from "@t3tools/shared/brand";
import { type ComponentRef, useRef, useState } from "react";
import {
  ActivityIndicator,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import type { PairProps } from "../types";
import { FeedbackButton } from "./FeedbackSheet";
import { Notice, usePalette } from "./elements";

// The desktop supplies both /pair links and short codes. Keep these inputs separate
// so a pasted secret is never echoed in a visible address field.
export function PairScreen({ onPair, onFeedback, busy, error }: PairProps) {
  const p = usePalette();
  const [manual, setManual] = useState(false);
  const [host, setHost] = useState("");
  const [secret, setSecret] = useState("");
  const secretInput = useRef<ComponentRef<typeof TextInput>>(null);
  const disabled = busy || !secret.trim() || (manual && !host.trim());
  const submit = () => {
    if (!disabled) onPair(manual ? host.trim() : secret.trim(), manual ? secret.trim() : "");
  };

  return (
    <SafeAreaView style={{ flex: 1, backgroundColor: p.grouped }}>
      <ScrollView
        contentContainerStyle={s.scroll}
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="interactive"
      >
        <View style={s.page}>
          <View style={s.emblem}>
            <Ionicons name="desktop-outline" size={49} color={p.ink} />
            <Ionicons name="link" size={23} color={p.accent} />
            <Ionicons name="phone-portrait-outline" size={37} color={p.ink} />
          </View>
          <Text style={[s.brand, { color: p.accent }]}>{BRAND_NAME}</Text>
          <Text accessibilityRole="header" style={[s.heading, { color: p.ink }]}>
            Pair a computer
          </Text>
          <Text style={[s.intro, { color: p.secondary }]}>
            Keep your computer awake. Use Tailscale or a trusted LAN. HTTP connections on a LAN send
            messages and credentials without encryption.
          </Text>
          <View style={[s.tabs, { backgroundColor: p.field }]}>
            {["Pairing link", "Address & code"].map((label, index) => {
              const selected = manual === (index === 1);
              return (
                <Pressable
                  key={label}
                  accessibilityRole="tab"
                  accessibilityState={{ selected }}
                  disabled={busy}
                  onPress={() => {
                    if (selected) return;
                    setSecret("");
                    setManual(index === 1);
                  }}
                  style={[s.tab, selected && { backgroundColor: p.canvas }]}
                >
                  <Text style={[s.tabText, { color: selected ? p.ink : p.secondary }]}>
                    {label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
          <View style={[s.form, { backgroundColor: p.canvas }]}>
            {manual && (
              <TextInput
                accessibilityLabel="Private computer address and port"
                placeholder="192.168.1.20:3773"
                placeholderTextColor={p.secondary}
                value={host}
                onChangeText={setHost}
                autoCapitalize="none"
                autoCorrect={false}
                editable={!busy}
                keyboardType="url"
                returnKeyType="next"
                onSubmitEditing={() => secretInput.current?.focus()}
                style={[
                  s.field,
                  {
                    color: p.ink,
                    borderBottomWidth: StyleSheet.hairlineWidth,
                    borderColor: p.line,
                  },
                ]}
              />
            )}
            <TextInput
              ref={secretInput}
              accessibilityLabel={manual ? "Pairing code" : "Pairing link"}
              placeholder={manual ? "Pairing code" : "Paste a pairing link"}
              placeholderTextColor={p.secondary}
              value={secret}
              onChangeText={setSecret}
              autoCapitalize="none"
              autoCorrect={false}
              textContentType="none"
              secureTextEntry
              editable={!busy}
              returnKeyType="go"
              onSubmitEditing={submit}
              style={[s.field, { color: p.ink }]}
            />
          </View>
          <Text style={[s.help, { color: p.secondary }]}>
            In {BRAND_NAME} on your computer, choose a private address in Connections, then open
            Settings → Sharing &amp; access to create a pairing {manual ? "code" : "link"}.
          </Text>
          {error && <Notice message={error} />}
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Pair computer"
            accessibilityState={{ disabled, busy }}
            disabled={disabled}
            onPress={submit}
            style={({ pressed }) => [
              s.connect,
              { backgroundColor: p.accent, opacity: pressed || disabled ? 0.55 : 1 },
            ]}
          >
            {busy ? (
              <ActivityIndicator color={p.onAccent} />
            ) : (
              <Text style={[s.action, { color: p.onAccent }]}>Pair computer</Text>
            )}
          </Pressable>
          <FeedbackButton onPress={onFeedback} />
        </View>
      </ScrollView>
    </SafeAreaView>
  );
}

const s = StyleSheet.create({
  scroll: { flexGrow: 1, justifyContent: "center", padding: 24 },
  page: { width: "100%", maxWidth: 430, alignSelf: "center" },
  emblem: {
    flexDirection: "row",
    justifyContent: "center",
    alignItems: "center",
    gap: 10,
    marginBottom: 22,
  },
  brand: { fontSize: 15, fontWeight: "600", textAlign: "center" },
  heading: {
    fontSize: 31,
    fontWeight: "700",
    textAlign: "center",
    letterSpacing: -0.7,
    marginVertical: 8,
  },
  intro: { fontSize: 16, textAlign: "center", marginBottom: 28 },
  tabs: { flexDirection: "row", padding: 3, borderRadius: 13, marginBottom: 14 },
  tab: {
    flex: 1,
    minHeight: 42,
    justifyContent: "center",
    alignItems: "center",
    borderRadius: 11,
    paddingHorizontal: 5,
  },
  tabText: { fontSize: 14, fontWeight: "600", textAlign: "center" },
  form: { borderRadius: 16, paddingHorizontal: 16 },
  field: { fontSize: 17, paddingVertical: 16 },
  help: { fontSize: 14, marginHorizontal: 5, marginVertical: 14 },
  connect: {
    minHeight: 52,
    padding: 12,
    borderRadius: 16,
    alignItems: "center",
    justifyContent: "center",
    marginTop: 10,
  },
  action: { fontSize: 17, fontWeight: "600" },
});
