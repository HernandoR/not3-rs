import { describe, expect, it } from "vite-plus/test";

import { resolveNativeWebviewBounds } from "./nativeWebviewBounds";

const rect = (left: number, top: number, width: number, height: number) =>
  ({ left, top, right: left + width, bottom: top + height }) as DOMRect;

describe("resolveNativeWebviewBounds", () => {
  it("covers the page element where its panel shows it", () => {
    expect(resolveNativeWebviewBounds(rect(100, 50, 400, 300), rect(80, 40, 600, 600))).toEqual({
      x: 100,
      y: 50,
      width: 400,
      height: 300,
    });
  });

  it("clips a page larger than its panel to the panel, since a native webview draws above it", () => {
    expect(resolveNativeWebviewBounds(rect(100, 50, 1200, 900), rect(100, 50, 600, 400))).toEqual({
      x: 100,
      y: 50,
      width: 600,
      height: 400,
    });
  });

  it("hides the webview when nothing of the page shows", () => {
    expect(resolveNativeWebviewBounds(rect(0, 0, 100, 100), rect(200, 200, 50, 50))).toBeNull();
  });
});
