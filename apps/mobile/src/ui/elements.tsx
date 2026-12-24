import Ionicons from "@expo/vector-icons/Ionicons";
import type { ComponentProps } from "react";
import { ActivityIndicator, Pressable, StyleSheet, Text, useColorScheme, View } from "react-native";

const light = {
  canvas: "#FFFFFF",
  grouped: "#F2F3F7",
  field: "#E7E9EF",
  ink: "#16191F",
  secondary: "#626774",
  line: "#D7DAE1",
  accent: "#245BD5",
  tint: "#DFE9FF",
  danger: "#B02429",
  alert: "#FDECEB",
  warning: "#985400",
  onAccent: "#FFFFFF",
};
const dark = {
  canvas: "#101114",
  grouped: "#191B20",
  field: "#282B33",
  ink: "#F8F9FB",
  secondary: "#ACB1C0",
  line: "#373B45",
  accent: "#83ABFF",
  tint: "#1E335B",
  danger: "#FF9896",
  alert: "#391F22",
  warning: "#FFC372",
  onAccent: "#08172E",
};

export function usePalette() {
  return useColorScheme() === "dark" ? dark : light;
}

type Icon = ComponentProps<typeof Ionicons>["name"];

export function IconButton({
  name,
  label,
  onPress,
  busy,
  disabled,
  primary,
}: {
  name: Icon;
  label: string;
  onPress: () => void;
  busy?: boolean;
  disabled?: boolean;
  primary?: boolean;
}) {
  const p = usePalette();
  const color = primary ? p.onAccent : p.accent;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      disabled={disabled || busy}
      onPress={onPress}
      style={({ pressed }) => [styles.target, { opacity: pressed || disabled ? 0.45 : 1 }]}
    >
      <View style={[styles.icon, primary && { backgroundColor: p.accent }]}>
        {busy ? (
          <ActivityIndicator color={color} />
        ) : (
          <Ionicons name={name} size={22} color={color} />
        )}
      </View>
    </Pressable>
  );
}

export function Notice({ message }: { message: string }) {
  const p = usePalette();
  return (
    <View style={[styles.notice, { backgroundColor: p.alert }]}>
      <Ionicons name="alert-circle" color={p.danger} size={19} />
      <Text accessibilityRole="alert" style={{ flex: 1, color: p.danger }}>
        {message}
      </Text>
    </View>
  );
}

export function Empty({ icon, title, hint }: { icon: Icon; title: string; hint: string }) {
  const p = usePalette();
  return (
    <View style={styles.empty}>
      <Ionicons name={icon} size={38} color={p.secondary} />
      <Text style={[styles.title, { color: p.ink }]}>{title}</Text>
      <Text style={[styles.hint, { color: p.secondary }]}>{hint}</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  target: { width: 44, height: 44, alignItems: "center", justifyContent: "center" },
  icon: { width: 34, height: 34, borderRadius: 17, alignItems: "center", justifyContent: "center" },
  notice: { margin: 12, borderRadius: 12, padding: 12, flexDirection: "row", gap: 8 },
  empty: { flex: 1, alignItems: "center", justifyContent: "center", padding: 24, gap: 8 },
  title: { fontSize: 19, fontWeight: "600", textAlign: "center" },
  hint: { fontSize: 15, textAlign: "center", maxWidth: 330 },
});
