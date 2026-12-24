import Ionicons from "@expo/vector-icons/Ionicons";
import { useState } from "react";
import {
  ActivityIndicator,
  Alert,
  FlatList,
  KeyboardAvoidingView,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  useWindowDimensions,
  View,
} from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import type { WorkspaceProps } from "../types";
import { ConversationPane } from "./ConversationPane";
import { Empty, IconButton, Notice, usePalette } from "./elements";
import { clearSentDraft, filterThreads, sidebarWidth } from "./layout";

export function Workspace(props: WorkspaceProps) {
  const p = usePalette();
  const { width, height } = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const column = sidebarWidth(width - insets.left - insets.right, height);
  const [search, setSearch] = useState("");
  const [drafts, setDrafts] = useState(new Map<string, string>());
  const selected = props.selectedId;
  const draft = selected === null ? "" : (drafts.get(selected) ?? "");
  const send = async () => {
    if (selected === null || props.busy || !draft.trim()) return;
    if (await props.onSend(draft)) {
      setDrafts((current) => clearSentDraft(current, selected, draft));
    }
  };
  const showList = column !== null || props.selectedId === null;
  const showDetail = column !== null || props.selectedId !== null;
  return (
    <KeyboardAvoidingView style={{ flex: 1, backgroundColor: p.canvas }} behavior="padding">
      <SafeAreaView style={s.window}>
        {showList && (
          <View
            style={[
              column === null
                ? s.fill
                : { width: column, borderEndWidth: StyleSheet.hairlineWidth },
              { backgroundColor: p.grouped, borderColor: p.line },
            ]}
          >
            <Sidebar {...props} search={search} onSearch={setSearch} />
          </View>
        )}
        {showDetail && (
          <View style={s.fill}>
            {selected === null ? (
              <Empty
                icon="chatbubbles-outline"
                title="Select a thread"
                hint="Open a conversation to send messages and review requests."
              />
            ) : (
              <ConversationPane
                {...props}
                compact={column === null}
                draft={draft}
                onDraft={(value) => setDrafts((current) => new Map(current).set(selected, value))}
                send={() => void send()}
              />
            )}
          </View>
        )}
      </SafeAreaView>
    </KeyboardAvoidingView>
  );
}

function Sidebar({
  session,
  threads,
  selectedId,
  onSelect,
  onRefresh,
  loading,
  busy,
  onDisconnect,
  error,
  search,
  onSearch,
}: WorkspaceProps & { search: string; onSearch: (text: string) => void }) {
  const p = usePalette();
  const filtered = filterThreads(threads, search);
  const disconnect = () =>
    Alert.alert(
      "Disconnect this device?",
      "Your computer will keep running its tasks. You’ll need to pair again to reconnect.",
      [
        { text: "Cancel", style: "cancel" },
        { text: "Disconnect", style: "destructive", onPress: onDisconnect },
      ],
    );
  return (
    <>
      <View style={s.top}>
        <Ionicons name="desktop-outline" size={18} color={p.secondary} />
        <Text numberOfLines={1} style={[s.computer, { color: p.secondary }]}>
          {session.label || session.baseUrl}
        </Text>
        <IconButton name="refresh" label="Refresh threads" onPress={onRefresh} busy={loading} />
        <IconButton
          name="log-out-outline"
          label="Disconnect computer"
          onPress={disconnect}
          disabled={busy}
        />
      </View>
      <Text accessibilityRole="header" style={[s.heading, { color: p.ink }]}>
        Threads
      </Text>
      <View style={[s.search, { backgroundColor: p.field }]}>
        <Ionicons name="search" color={p.secondary} size={18} />
        <TextInput
          accessibilityLabel="Search threads or projects"
          value={search}
          onChangeText={onSearch}
          autoCapitalize="none"
          autoCorrect={false}
          placeholder="Threads or projects"
          placeholderTextColor={p.secondary}
          clearButtonMode="while-editing"
          returnKeyType="search"
          style={[s.searchText, { color: p.ink }]}
        />
      </View>
      {error && selectedId === null && <Notice message={error} />}
      <FlatList
        data={filtered}
        keyboardDismissMode="on-drag"
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={s.list}
        keyExtractor={(item) => item.id}
        ListEmptyComponent={
          loading ? (
            <ActivityIndicator style={s.fill} color={p.accent} />
          ) : search.trim() ? (
            <Empty icon="search" title="No matches" hint="Try a different title or project." />
          ) : !error ? (
            <Empty
              icon="chatbubble-outline"
              title="No threads yet"
              hint="Start a thread on your computer, then refresh here."
            />
          ) : (
            <></>
          )
        }
        renderItem={({ item }) => {
          const selected = selectedId === item.id;
          return (
            <Pressable
              accessibilityRole="button"
              accessibilityState={{ selected }}
              onPress={() => onSelect(item.id)}
              style={({ pressed }) => [
                s.row,
                { backgroundColor: selected ? p.tint : pressed ? p.field : "transparent" },
              ]}
            >
              <View style={s.fill}>
                <Text numberOfLines={2} style={[s.thread, { color: selected ? p.accent : p.ink }]}>
                  {item.title || "Untitled thread"}
                </Text>
                {item.project ? (
                  <View style={s.project}>
                    <Ionicons name="folder-outline" size={14} color={p.secondary} />
                    <Text numberOfLines={1} style={[s.projectName, { color: p.secondary }]}>
                      {item.project}
                    </Text>
                  </View>
                ) : null}
              </View>
              <Ionicons
                name="chevron-forward"
                size={16}
                color={selected ? p.accent : p.secondary}
              />
            </Pressable>
          );
        }}
      />
    </>
  );
}

const s = StyleSheet.create({
  fill: { flex: 1 },
  window: { flex: 1, flexDirection: "row" },
  top: {
    flexDirection: "row",
    alignItems: "center",
    paddingStart: 20,
    paddingEnd: 8,
    paddingTop: 4,
  },
  computer: { flex: 1, fontSize: 15, fontWeight: "500", marginStart: 8 },
  heading: {
    fontWeight: "700",
    fontSize: 31,
    letterSpacing: -0.7,
    marginHorizontal: 20,
    marginVertical: 8,
  },
  search: {
    flexDirection: "row",
    gap: 7,
    alignItems: "center",
    paddingHorizontal: 10,
    marginHorizontal: 15,
    borderRadius: 12,
  },
  searchText: { flex: 1, minHeight: 42, fontSize: 16 },
  list: { flexGrow: 1, padding: 10 },
  row: {
    padding: 12,
    flexDirection: "row",
    alignItems: "center",
    borderRadius: 14,
    gap: 10,
    minHeight: 55,
  },
  thread: { fontSize: 16, fontWeight: "600" },
  project: { flexDirection: "row", marginTop: 5, alignItems: "center", gap: 6 },
  projectName: { fontSize: 14, flex: 1 },
});
