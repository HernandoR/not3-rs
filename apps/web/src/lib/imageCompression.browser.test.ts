import { describe, expect, it, vi } from "vite-plus/test";
import { server } from "vite-plus/test/browser";
import { createComposerImageThumbnail, prepareImageForAttachment } from "./imageCompression";

async function makeImage(
  colorSpace: PredefinedColorSpace,
  fill: string,
  type: string,
): Promise<File> {
  const canvas = new OffscreenCanvas(2400, 1600);
  const context = canvas.getContext("2d", { colorSpace });
  if (!context) throw new Error("no 2d context");
  context.fillStyle = fill;
  context.fillRect(0, 0, 2400, 1600);
  const blob = await canvas.convertToBlob({ type, quality: 0.95 });
  return new File([blob], `shot.${type.slice(6)}`, { type });
}

/** `raw` ignores any embedded profile, as a reader without color management would. */
async function readPixel(file: Blob, raw = false): Promise<number[]> {
  const bitmap = await createImageBitmap(file, { colorSpaceConversion: raw ? "none" : "default" });
  const colorSpace = raw ? "srgb" : "display-p3";
  const canvas = new OffscreenCanvas(1, 1);
  const context = canvas.getContext("2d", { colorSpace });
  if (!context) throw new Error("no 2d context");
  context.drawImage(bitmap, 0, 0, 1, 1);
  bitmap.close();
  return Array.from(context.getImageData(0, 0, 1, 1, { colorSpace }).data.slice(0, 3));
}

async function expectSameColors(actual: Blob, expected: Blob) {
  expectNear(await readPixel(actual), await readPixel(expected));
  // WebKit's canvas color conversion loses precision at 8 bits, so raw pixels get a wider margin there.
  expectNear(
    await readPixel(actual, true),
    await readPixel(expected, true),
    server.browser === "webkit" ? 4 : 2,
  );
}

function expectNear(actual: number[], expected: number[], tolerance = 2) {
  expected.forEach((channel, index) =>
    expect(Math.abs(actual[index]! - channel)).toBeLessThanOrEqual(tolerance),
  );
}

describe("prepareImageForAttachment encoding", () => {
  // Main-thread canvas encodes are idle tasks and Blob reads wait behind busy frames.
  it("decodes, resizes and encodes off the main thread", async () => {
    const source = await makeImage("srgb", "#ff0000", "image/png");
    const convertToBlob = vi.spyOn(OffscreenCanvas.prototype, "convertToBlob");
    const decode = vi.spyOn(window, "createImageBitmap");
    try {
      const [result, thumbnail] = await Promise.all([
        prepareImageForAttachment(source, 20 * 1024 * 1024),
        createComposerImageThumbnail(source),
      ]);
      if (!result.ok) throw new Error(result.reason);
      expect(result.imageSize).toEqual({ width: 2000, height: 1333 });
      expect(thumbnail).toMatch(/^data:image\/png;base64,/);
      expect(convertToBlob).not.toHaveBeenCalled();
      expect(decode).not.toHaveBeenCalled();
    } finally {
      convertToBlob.mockRestore();
      decode.mockRestore();
    }
  });
});

describe("prepareImageForAttachment color", () => {
  // P3 green lies outside sRGB, so an sRGB canvas clips it; a P3 canvas would turn sRGB red's
  // stored (255,0,0) into P3 values.
  it.each([
    ["Display P3 PNG", "display-p3", "color(display-p3 0 1 0)", "image/png"],
    ["sRGB PNG", "srgb", "#ff0000", "image/png"],
  ] as const)("keeps a downscaled %s in its own color space", async (_, space, fill, type) => {
    const source = await makeImage(space, fill, type);

    const result = await prepareImageForAttachment(source, 20 * 1024 * 1024);
    if (!result.ok) throw new Error(result.reason);
    expect(result.recompressed).toBe(true);
    expect(result.imageSize).toEqual({ width: 2000, height: 1333 });
    await expectSameColors(result.file, source);
  });
});

describe("prepareImageForAttachment wide gamut", () => {
  it("re-encodes an over-budget Display P3 image as JPEG, not WebP, which drops its profile in WebKit", async () => {
    // Noise keeps the PNG far over the budget, so the fit step cannot satisfy it and the encoder chooses the format.
    const { width, height } = { width: 2000, height: 1333 };
    const pixels = new Uint8ClampedArray(width * height * 4);
    for (let index = 0; index < pixels.length; index += 1) pixels[index] = Math.random() * 256;
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext("2d", { colorSpace: "display-p3" });
    if (!context) throw new Error("no 2d context");
    context.putImageData(new ImageData(pixels, width, height, { colorSpace: "display-p3" }), 0, 0);
    const source = new File([await canvas.convertToBlob({ type: "image/png" })], "noise.png", {
      type: "image/png",
    });

    const result = await prepareImageForAttachment(source, 4 * 1024 * 1024);
    if (!result.ok) throw new Error(result.reason);
    expect(result.recompressed).toBe(true);
    expect(result.file.type).toBe("image/jpeg");
  });
});
