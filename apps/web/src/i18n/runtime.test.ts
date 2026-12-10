import { afterEach, expect, it, vi } from "vite-plus/test";

vi.mock("gt-react", () => ({
  getTranslationsSnapshot: async (locale: string) => ({ [locale]: { greeting: locale } }),
}));
vi.mock("./initializeI18n", () => ({ initializeI18n: () => {} }));
vi.mock("./messages", () => ({ setActiveLocale: () => {} }));
vi.mock("../hooks/useSettings", () => ({
  getClientSettings: () => ({ language: "en" }),
  isClientSettingsHydrated: () => false,
  subscribeClientSettings: () => () => {},
  updateClientSettings: async () => {},
}));

afterEach(() => vi.unstubAllGlobals());

it("starts in the language the desktop host saved, before the settings load", async () => {
  vi.stubGlobal("window", {
    addEventListener: () => {},
    desktopBridge: { getSavedLanguage: () => "de", getPreferredSystemLanguages: () => [] },
  });
  vi.stubGlobal("document", { documentElement: { lang: "" } });
  vi.stubGlobal("navigator", { languages: ["en-US"] });
  const { getI18nSnapshot, startI18n, whenLocaleReady } = await import("./runtime");

  startI18n();
  await whenLocaleReady();

  expect(getI18nSnapshot().locale).toBe("de");
});
