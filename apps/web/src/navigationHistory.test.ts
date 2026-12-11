import { afterEach, describe, expect, it, vi } from "vite-plus/test";

import { canNavigateHistory, subscribeToNavigationHistory } from "./navigationHistory";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("navigation history without the Navigation API", () => {
  it("keeps both directions enabled and subscribes to nothing", () => {
    vi.stubGlobal("window", {});
    const onChange = vi.fn();
    const unsubscribe = subscribeToNavigationHistory(onChange);

    expect(canNavigateHistory("back")).toBe(true);
    expect(canNavigateHistory("forward")).toBe(true);
    expect(() => unsubscribe()).not.toThrow();
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe("navigation history with the Navigation API", () => {
  it("reads availability from the entry list and forwards entry changes", () => {
    const navigation = {
      canGoBack: false,
      canGoForward: true,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    };
    vi.stubGlobal("window", { navigation });
    const onChange = () => {};
    const unsubscribe = subscribeToNavigationHistory(onChange);

    expect(canNavigateHistory("back")).toBe(false);
    expect(canNavigateHistory("forward")).toBe(true);
    expect(navigation.addEventListener).toHaveBeenCalledWith("currententrychange", onChange);
    unsubscribe();
    expect(navigation.removeEventListener).toHaveBeenCalledWith("currententrychange", onChange);
  });
});
