import { act, render, type Screen } from "../../../test/render";
import { expect, it, vi } from "vite-plus/test";
import { AttachmentImage } from "./AttachmentImage";
import { decodeImagePreview } from "../files/decodeImagePreview";

vi.mock("../files/decodeImagePreview", () => ({
  decodeImagePreview: vi.fn(),
}));

const revokeUrl = vi.fn();
const bitmap = new Blob(["png"], { type: "image/png" });

function setup() {
  revokeUrl.mockReset();
  vi.mocked(decodeImagePreview).mockReset().mockResolvedValue(bitmap);
}

function image(screen: Screen) {
  const img = screen.container.querySelector("img");
  expect(img).not.toBeNull();
  return img!;
}

// Stands in for the browser failing to decode the current source.
async function failDecode(screen: Screen) {
  const img = image(screen);
  await act(() => {
    img.dispatchEvent(new Event("error"));
  });
  await act(() => vi.dynamicImportSettled());
  return img;
}

it.each([
  { name: "photo.HEIC", mimeType: undefined, heif: true },
  { name: "scan.TIFF", mimeType: undefined, heif: false },
])(
  "converts $name after native decoding fails and releases its preview",
  async ({ name, mimeType, heif }) => {
    setup();
    using _createUrl = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:jpeg");
    using _revokeUrl = vi.spyOn(URL, "revokeObjectURL").mockImplementation(revokeUrl);
    // The test host does not exist, so the browser may fail the image on its own before
    // failDecode does. Count every image error to check conversion never starts before one.
    let imageErrors = 0;
    const countImageError = (event: Event) => {
      if (event.target instanceof HTMLImageElement) imageErrors += 1;
    };
    window.addEventListener("error", countImageError, true);
    using _stopCounting = {
      [Symbol.dispose]: () => window.removeEventListener("error", countImageError, true),
    };
    await using screen = await render(
      <AttachmentImage src="https://environment.test/photo" name={name} mimeType={mimeType} />,
    );
    expect(vi.mocked(decodeImagePreview).mock.calls.length).toBeLessThanOrEqual(imageErrors);
    await failDecode(screen);
    expect(image(screen).getAttribute("src")).toBe("blob:jpeg");
    expect(decodeImagePreview).toHaveBeenCalledWith(
      "https://environment.test/photo",
      heif,
      expect.any(AbortSignal),
      false,
    );
    await screen.unmount();
    expect(revokeUrl).toHaveBeenCalledWith("blob:jpeg");
  },
);
