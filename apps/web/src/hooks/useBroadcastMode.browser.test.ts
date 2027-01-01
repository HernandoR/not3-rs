import { expect, it, vi } from "vite-plus/test";
import { maskBroadcastText } from "./useBroadcastMode";

it("hides pairing codes and QR surfaces while enabled, then removes masks and listeners", () => {
  const panel = document.createElement("div");
  const field = document.createElement("textarea");
  field.setAttribute("data-broadcast-field", "");
  field.value = "short-code";
  const qr = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  qr.setAttribute("data-broadcast-private", "");
  panel.append(field, qr);
  document.body.append(panel);
  using _panel = { [Symbol.dispose]: () => panel.remove() };
  const stop = maskBroadcastText(document);
  try {
    expect(getComputedStyle(qr).visibility).toBe("hidden");
    if (CSS.supports("-webkit-text-security: disc")) {
      expect(getComputedStyle(field).getPropertyValue("-webkit-text-security")).toBe("disc");
    }
    expect(field.value).toBe("short-code");
  } finally {
    stop?.();
  }
  expect(getComputedStyle(qr).visibility).toBe("visible");
  field.value = "demo@example.org";
  field.dispatchEvent(new Event("input", { bubbles: true }));
  expect(field.hasAttribute("data-broadcast-mask")).toBe(false);
  expect(CSS.highlights.has("broadcast")).toBe(false);
});

it("covers an entire sensitive block when a system webview lacks highlights or stylesheet adoption", async () => {
  vi.stubGlobal("Highlight", undefined);
  vi.stubGlobal("CSSStyleSheet", undefined);
  using _globals = { [Symbol.dispose]: () => vi.unstubAllGlobals() };
  const editor = document.createElement("p");
  editor.textContent = "public";
  const host = document.createElement("div");
  host.attachShadow({ mode: "open" }).textContent = "demo@example.org";
  document.body.append(editor, host);
  using _nodes = {
    [Symbol.dispose]: () => {
      editor.remove();
      host.remove();
    },
  };
  const stop = maskBroadcastText(document);
  try {
    expect(host.hasAttribute("data-broadcast-mask")).toBe(true);
    expect(getComputedStyle(host).clipPath).toBe("inset(50%)");
    expect(editor.hasAttribute("data-broadcast-mask")).toBe(false);
    editor.textContent = "password=mocksecret";
    await vi.waitFor(() => expect(editor.hasAttribute("data-broadcast-mask")).toBe(true));
    editor.textContent = "public";
    await vi.waitFor(() => expect(editor.hasAttribute("data-broadcast-mask")).toBe(false));
  } finally {
    stop?.();
  }
  expect(host.hasAttribute("data-broadcast-mask")).toBe(false);
  expect(host.shadowRoot?.textContent).toBe("demo@example.org");
});

it("masks pasted and streamed credentials without editing the underlying message", async () => {
  const editor = document.createElement("p");
  editor.contentEditable = "true";
  editor.textContent = "Contact demo@example.org";
  document.body.append(editor);
  using _editor = { [Symbol.dispose]: () => editor.remove() };
  const field = document.createElement("input");
  document.body.append(field);
  using _field = { [Symbol.dispose]: () => field.remove() };
  const stop = maskBroadcastText(document);
  using _mask = { [Symbol.dispose]: () => stop?.() };
  const expectFieldMasked = (masked: boolean) =>
    vi.waitFor(() => expect(field.hasAttribute("data-broadcast-mask")).toBe(masked));
  field.setAttribute("value", "192.0.2.1");
  await expectFieldMasked(true);
  field.removeAttribute("value");
  await expectFieldMasked(false);
  field.value = "demo@example.org";
  field.dispatchEvent(new Event("input", { bubbles: true }));
  await expectFieldMasked(true);
  field.value = "public";
  field.dispatchEvent(new Event("input", { bubbles: true }));
  await expectFieldMasked(false);
  const expectMasked = (...expected: string[]) =>
    vi.waitFor(() => {
      const masked = Array.from(CSS.highlights.get("broadcast") ?? [], (range) =>
        range.startContainer.textContent?.slice(range.startOffset, range.endOffset),
      );
      expect(masked).toEqual(expected);
    });
  await expectMasked("demo@example.org");
  const text = document.createTextNode(" at 192.0.2.1");
  editor.append(text);
  await expectMasked("demo@example.org", "192.0.2.1");
  text.data = " sk-ant-api03-fakeSecret";
  await expectMasked("demo@example.org", "sk-ant-api03-fakeSecret");
  await vi.waitFor(() =>
    expect(editor.textContent).toBe("Contact demo@example.org sk-ant-api03-fakeSecret"),
  );
  const suffix = document.createElement("strong");
  suffix.textContent = "example.org";
  editor.replaceChildren("demo@", suffix);
  await expectMasked("demo@", "example.org");
  const preview = document.createElement("div");
  const shadow = preview.attachShadow({ mode: "open" });
  shadow.innerHTML = "<div data-line><span>file@</span><span>example.org</span></div>";
  editor.replaceWith(preview);
  await expectMasked("file@", "example.org");
  const price = document.createElement("span");
  const amount = document.createTextNode("12.50");
  price.append(amount, " USD");
  shadow.replaceChildren(price);
  await expectMasked("12.50", " USD");
  amount.data = "8.00";
  await expectMasked("8.00", " USD");
  shadow.textContent = "192.0.2.1";
  await expectMasked("192.0.2.1");
  preview.remove();
  await expectMasked();
});
