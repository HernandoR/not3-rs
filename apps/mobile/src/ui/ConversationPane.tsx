import Ionicons from "@expo/vector-icons/Ionicons";
import { useRef } from "react";
import {
  ActivityIndicator,
  FlatList,
  Keyboard,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";

import type { Conversation, WorkspaceProps } from "../types";
import { Empty, IconButton, Notice, usePalette } from "./elements";

type Message = Conversation["messages"][number];
type Props = Omit<WorkspaceProps, "onDraft"> & {
  compact: boolean;
  draft: string;
  onDraft: (text: string) => void;
  send: () => void;
};

export function ConversationPane({
  compact,
  session,
  threads,
  selectedId,
  onSelect,
  loading,
  onRefresh,
  error,
  conversation,
  busy,
  onApprove,
  draft,
  onDraft,
  send,
}: Props) {
  const p = usePalette();
  const list = useRef<FlatList<Message>>(null);
  const current = threads.find((thread) => thread.id === selectedId);
  const requests = conversation?.approvals ?? [];
  const disabled = !current || !conversation || !!error || busy;
  return (
    <>
      <View style={[s.top, { borderColor: p.line }]}>
        {compact && (
          <IconButton name="chevron-back" label="Back to threads" onPress={() => onSelect(null)} />
        )}
        <View style={s.heading}>
          <Text accessibilityRole="header" numberOfLines={1} style={[s.title, { color: p.ink }]}>
            {current?.title || "Thread"}
          </Text>
          {compact ? (
            <View style={s.context}>
              <Ionicons name="desktop-outline" size={14} color={p.secondary} />
              <Text
                numberOfLines={1}
                ellipsizeMode="middle"
                style={[s.host, { color: p.secondary }]}
              >
                {session.label || session.baseUrl}
              </Text>
              {!!current?.project && (
                <Text numberOfLines={1} style={[s.project, { color: p.secondary }]}>
                  {"· "}
                  {current.project}
                </Text>
              )}
            </View>
          ) : (
            !!current?.project && (
              <Text numberOfLines={1} style={{ color: p.secondary }}>
                {current.project}
              </Text>
            )
          )}
        </View>
        <IconButton
          name="refresh"
          label="Refresh conversation"
          onPress={onRefresh}
          busy={loading}
        />
      </View>
      {error && <Notice message={error} />}
      {requests.length > 0 && (
        <Pressable
          accessibilityRole="button"
          onPress={() => {
            Keyboard.dismiss();
            list.current?.scrollToOffset({ offset: 0 });
          }}
          style={[s.review, { backgroundColor: p.grouped }]}
        >
          <Ionicons name="shield-checkmark-outline" size={18} color={p.warning} />
          <Text style={[s.bold, { color: p.warning }]}>
            Review pending requests ({requests.length})
          </Text>
          <Ionicons name="arrow-down" size={16} color={p.warning} />
        </Pressable>
      )}
      {!conversation && loading ? (
        <ActivityIndicator style={s.fill} color={p.accent} />
      ) : requests.length || conversation?.messages.length ? (
        <FlatList
          key={selectedId}
          ref={list}
          inverted
          contentContainerStyle={s.content}
          keyboardDismissMode="interactive"
          keyboardShouldPersistTaps="handled"
          data={conversation?.messages.slice().reverse() ?? []}
          keyExtractor={(item) => item.id}
          ListHeaderComponent={
            <>
              {requests.map((request) => (
                <View
                  key={request.id}
                  style={[s.request, { backgroundColor: p.grouped, borderColor: p.line }]}
                >
                  <Text style={[s.bold, { color: p.warning }]}>Approval needed</Text>
                  <Text style={[s.title, { color: p.ink }]}>{request.title}</Text>
                  <Text selectable style={[s.code, { color: p.ink }]}>
                    {request.detail}
                  </Text>
                  <View style={s.actions}>
                    {[
                      { label: "Decline", allow: false },
                      { label: "Allow once", allow: true },
                    ].map(({ label, allow }) => (
                      <Pressable
                        key={label}
                        accessibilityRole="button"
                        accessibilityLabel={label + " · " + request.title}
                        disabled={disabled}
                        onPress={() => {
                          if (selectedId) onApprove(selectedId, request.id, allow);
                        }}
                        style={({ pressed }) => [
                          s.action,
                          {
                            backgroundColor: allow ? p.accent : p.field,
                            opacity: pressed || disabled ? 0.45 : 1,
                          },
                        ]}
                      >
                        <Text style={[s.bold, { color: allow ? p.onAccent : p.ink }]}>{label}</Text>
                      </Pressable>
                    ))}
                  </View>
                </View>
              ))}
            </>
          }
          renderItem={({ item }) => <MessageRow message={item} />}
        />
      ) : error ? (
        <View style={s.fill} />
      ) : (
        <Empty
          icon="chatbubble-outline"
          title="No messages yet"
          hint="Send a message to start this conversation."
        />
      )}
      <View style={s.composerWrap}>
        <View style={[s.composer, { backgroundColor: p.grouped, borderColor: p.line }]}>
          <TextInput
            key={selectedId}
            accessibilityLabel="Message"
            placeholder="Message"
            placeholderTextColor={p.secondary}
            multiline
            value={draft}
            onChangeText={onDraft}
            style={[s.input, { color: p.ink }]}
          />
          <IconButton
            primary
            name="arrow-up"
            label="Send message"
            onPress={() => {
              list.current?.scrollToOffset({ offset: 0 });
              send();
            }}
            disabled={disabled || !draft.trim()}
            busy={busy}
          />
        </View>
      </View>
    </>
  );
}

function MessageRow({ message }: { message: Message }) {
  const p = usePalette();
  const mine = message.role === "user";
  return (
    <View style={[s.message, mine && [s.bubble, { backgroundColor: p.tint }]]}>
      {!mine && <Text style={[s.role, { color: p.secondary }]}>{message.role}</Text>}
      <Text selectable style={{ color: p.ink, fontSize: 17 }}>
        {message.text || "No text content"}
      </Text>
    </View>
  );
}

const s = StyleSheet.create({
  fill: { flex: 1 },
  top: {
    borderBottomWidth: StyleSheet.hairlineWidth,
    flexDirection: "row",
    alignItems: "center",
    padding: 6,
  },
  heading: { flex: 1, paddingHorizontal: 9 },
  context: { flexDirection: "row", alignItems: "center", gap: 5, marginTop: 2 },
  host: { fontSize: 13, flexShrink: 1 },
  project: { fontSize: 13, maxWidth: "38%" },
  title: { fontSize: 17, fontWeight: "600" },
  review: {
    flexDirection: "row",
    justifyContent: "center",
    alignItems: "center",
    padding: 10,
    minHeight: 44,
    gap: 6,
  },
  bold: { fontSize: 15, fontWeight: "600", flexShrink: 1 },
  content: {
    alignSelf: "center",
    width: "100%",
    maxWidth: 800,
    paddingHorizontal: 18,
    paddingVertical: 10,
  },
  request: {
    borderRadius: 20,
    borderWidth: StyleSheet.hairlineWidth,
    padding: 15,
    marginVertical: 8,
    gap: 10,
  },
  code: { fontSize: 15, fontFamily: "Menlo" },
  actions: { flexDirection: "row", gap: 10 },
  action: {
    flex: 1,
    padding: 8,
    borderRadius: 12,
    minHeight: 44,
    alignItems: "center",
    justifyContent: "center",
  },
  composerWrap: { width: "100%", maxWidth: 800, alignSelf: "center", padding: 12 },
  composer: {
    flexDirection: "row",
    alignItems: "flex-end",
    minHeight: 48,
    borderRadius: 24,
    borderWidth: StyleSheet.hairlineWidth,
    padding: 2,
  },
  input: {
    flex: 1,
    fontSize: 17,
    minHeight: 44,
    maxHeight: 132,
    paddingVertical: 11,
    paddingStart: 16,
  },
  message: { marginVertical: 9, gap: 5 },
  role: { fontSize: 14, fontWeight: "600", textTransform: "capitalize" },
  bubble: {
    borderRadius: 19,
    maxWidth: "88%",
    alignSelf: "flex-end",
    paddingVertical: 11,
    paddingHorizontal: 15,
  },
});
