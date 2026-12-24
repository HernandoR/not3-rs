import { Platform } from "react-native";

// Keep the import named. Importing the entire React Native namespace lazily
// evaluates getters for optional native modules, including PushNotificationIOS.
export const isIPad = Platform.OS === "ios" && Platform.isPad;
