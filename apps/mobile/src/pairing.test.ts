import { clearSession, loadSession, saveSession } from "./secureSession.ts";
import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";
import { isSession, pair, requestPrivateJson, validateBaseUrl } from "./pairing.ts";

const baseUrl = "http://192.168.1.44:3773";
const descriptor = {
  label: "Work Mac",
  environmentId: "mac-id",
  orchestrationProtocolVersion: 2,
};
const bearer = { token_type: "Bearer", access_token: "session-token" };
const json = (body: unknown) => ({ ok: true, redirected: false, json: async () => body });

NodeTest.test("allows only canonical private LAN and shared tailnet IPv4 ranges", () => {
  for (const ip of [
    "10.0.1.1",
    "172.16.1.2",
    "172.31.255.254",
    "192.168.0.1",
    "100.64.0.1",
    "100.127.255.254",
  ]) {
    NodeAssert.equal(validateBaseUrl(" " + ip + ":65535 "), "http://" + ip + ":65535");
    NodeAssert.equal(validateBaseUrl("HTTPS://" + ip + "/"), "https://" + ip);
  }
  for (const invalid of [
    "",
    "0.0.0.0",
    "127.0.0.1",
    "169.254.1.1",
    "172.15.1.2",
    "172.32.1.2",
    "100.63.1.1",
    "100.128.1.1",
    "192.169.0.1",
    "10.0.0.256",
    "10.0.0.1:0",
    "10.0.0.1:65536",
    "010.0.0.1",
    "10.1",
    "167772161",
    "0x0a.0.0.1",
    "10.0.0.1.",
    "[::ffff:10.0.0.1]",
    "wss://10.0.0.1",
    "https://dev.local",
    "https://app.t3.codes",
    "foo.ts.net",
    "http://user:pass@192.168.2.2",
    "http://192.168.1.1@outside.example",
    "http://192.168.1.1\\@outside.example",
    "http://192.168.1.1\n.example",
    "http://10.0.0.1/pair",
    "http://10.0.0.1?token=abc",
  ])
    NodeAssert.throws(() => validateBaseUrl(invalid), /private IPv4/, invalid);
});

NodeTest.test(
  "exchanges a desktop link or manual code once, entirely on the selected host",
  async () => {
    for (const [host, code, isPad] of [
      [baseUrl + "/pair#token=PAIRCODE", "", true],
      [baseUrl + "/pair?token=PAIR%43ODE", "", false],
      ["192.168.1.44:3773", " PAIRCODE ", false],
    ] as const) {
      const urls: string[] = [];
      const session = await pair(host, code, {
        isPad,
        fetch: async (url, options) => {
          urls.push(url);
          NodeAssert.equal(options.redirect, "error");
          NodeAssert.equal(options.credentials, "omit");
          if (options.method === "GET") {
            NodeAssert.equal(options.body, undefined);
            return json(descriptor);
          }
          NodeAssert.equal(options.headers?.["Content-Type"], "application/x-www-form-urlencoded");
          const form = new URLSearchParams(options.body);
          NodeAssert.equal(
            form.get("grant_type"),
            "urn:ietf:params:oauth:grant-type:token-exchange",
          );
          NodeAssert.equal(form.get("subject_token"), "PAIRCODE");
          NodeAssert.equal(
            form.get("subject_token_type"),
            "urn:t3:params:oauth:token-type:environment-bootstrap",
          );
          NodeAssert.equal(
            form.get("requested_token_type"),
            "urn:ietf:params:oauth:token-type:access_token",
          );
          NodeAssert.equal(form.get("client_os"), "iOS");
          NodeAssert.equal(form.get("client_device_type"), isPad ? "tablet" : "mobile");
          return json(bearer);
        },
      });
      NodeAssert.deepEqual(urls, [
        baseUrl + "/.well-known/t3/environment",
        baseUrl + "/oauth/token",
      ]);
      NodeAssert.deepEqual(session, {
        baseUrl,
        token: bearer.access_token,
        label: descriptor.label,
        environmentId: descriptor.environmentId,
      });
      NodeAssert.equal(isSession(session), true);
      NodeAssert.equal(isSession({ ...session, token: "invalid\r\nheader" }), false);
    }
  },
);

NodeTest.test("rejects hosted, ambiguous or malformed links before performing I/O", async () => {
  let count = 0;
  const fetch = async () => {
    count++;
    return json({});
  };
  for (const [host, code] of [
    ["https://app.t3.codes/pair?host=10.1.2.3#token=secret", ""],
    [baseUrl + "/pair?host=8.8.8.8#token=secret", ""],
    [baseUrl + "/pair#token=secret&token=other", ""],
    [baseUrl + "/pair#token=%XX", ""],
    [baseUrl + "/pair#token=secret", "second"],
    [baseUrl, ""],
    [baseUrl, "http://outside.example"],
  ] as const)
    await NodeAssert.rejects(pair(host, code, { isPad: false, fetch }));
  NodeAssert.equal(count, 0);
});

NodeTest.test(
  "a bad descriptor cannot consume the code and unexpected auth replies are rejected",
  async () => {
    for (const response of [
      json({}),
      json({ ...descriptor, orchestrationProtocolVersion: 1 }),
      { ...json(descriptor), redirected: true },
    ]) {
      let count = 0;
      await NodeAssert.rejects(
        pair(baseUrl, "PAIRCODE", {
          isPad: false,
          fetch: async () => {
            count++;
            return response;
          },
        }),
      );
      NodeAssert.equal(count, 1);
    }
    for (const response of [
      json({}),
      json({ ...bearer, token_type: "DPoP" }),
      json({ ...bearer, access_token: "" }),
      { ...json(bearer), ok: false },
    ]) {
      await NodeAssert.rejects(
        pair(baseUrl, "PAIRCODE", {
          isPad: false,
          fetch: async (_, options) => (options.method === "GET" ? json(descriptor) : response),
        }),
      );
    }
  },
);

NodeTest.test(
  "ticket requests also forbid redirects and never echo bearer tokens from failures",
  async () => {
    const init = { method: "POST", headers: { Authorization: "Bearer SECRET" } } as const;
    await NodeAssert.rejects(
      requestPrivateJson(baseUrl, "/api/auth/websocket-ticket/rpc", init, async (_, options) => {
        NodeAssert.equal(options.redirect, "error");
        NodeAssert.equal(options.credentials, "omit");
        throw new Error("Bearer SECRET");
      }),
      /^Error: Cannot open a session/,
    );
    const controller = new AbortController();
    controller.abort();
    await NodeAssert.rejects(
      requestPrivateJson(baseUrl, "/api/auth/websocket-ticket/rpc", {
        ...init,
        signal: controller.signal,
      }),
      /cancelled/,
    );
  },
);

NodeTest.test(
  "Keychain storage is device-only, forgets invalid hosts and preserves locked records",
  async () => {
    const session = {
      baseUrl,
      token: bearer.access_token,
      label: descriptor.label,
      environmentId: descriptor.environmentId,
    };
    const entries = new Map<string, string>();
    const store: NonNullable<Parameters<typeof loadSession>[0]> = {
      WHEN_UNLOCKED_THIS_DEVICE_ONLY: 7,
      async setItemAsync(key, value, options) {
        NodeAssert.equal(options?.keychainAccessible, 7);
        entries.set(key, value);
      },
      async getItemAsync(key) {
        return entries.get(key) ?? null;
      },
      async deleteItemAsync(key) {
        entries.delete(key);
      },
    };
    NodeAssert.equal(await loadSession(store), null);
    await saveSession(session, store);
    NodeAssert.deepEqual(await loadSession(store), session);
    await NodeAssert.rejects(
      loadSession({
        ...store,
        async getItemAsync() {
          throw new Error("locked");
        },
      }),
      /locked/,
    );
    NodeAssert.equal(entries.size, 1);
    await clearSession(store);
    NodeAssert.equal(await loadSession(store), null);
    const external = { ...session, baseUrl: "https://public.example" };
    await NodeAssert.rejects(saveSession(external, store));
    for (const corrupt of [
      "bad JSON",
      JSON.stringify(external),
      JSON.stringify({ ...session, token: "" }),
    ]) {
      await saveSession(session, store);
      for (const key of entries.keys()) entries.set(key, corrupt);
      NodeAssert.equal(await loadSession(store), null);
      NodeAssert.equal(entries.size, 0);
    }
  },
);
