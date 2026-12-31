import { describe, expect, it } from "vite-plus/test";
import * as Schema from "effect/Schema";

import {
  ProviderAuthState,
  providerAuthCallbackKind,
  ChatGptReconnectProfile,
  ChatGptHandoffState,
} from "./providerSetup.ts";

const decodeState = Schema.decodeUnknownSync(ProviderAuthState);

describe("provider auth state", () => {
  it("drops auth variants from newer servers instead of rejecting the state", () => {
    const method = { id: "browser", name: "Browser", description: null, type: "agent" };
    expect(
      decodeState({
        instanceId: "cursor",
        phase: "waiting",
        flowId: null,
        authorizationUrl: null,
        expiresAt: null,
        message: null,
        methods: [method, { ...method, id: "passkey", type: "passkey" }],
        interaction: { type: "passkey", id: "passkey" },
        credentialOwner: "keychain",
      }),
    ).toEqual({
      instanceId: "cursor",
      phase: "waiting",
      flowId: null,
      authorizationUrl: null,
      expiresAt: null,
      message: null,
      methods: [method],
    });
  });

  it.each(["code", "url"] as const)(
    "keeps an explicit %s callback for every provider",
    (callbackKind) => {
      const decoded = decodeState({
        instanceId: "work",
        phase: "waiting",
        flowId: "flow",
        authorizationUrl: null,
        expiresAt: null,
        message: null,
        interaction: {
          type: "browser",
          id: "i",
          url: "https://example.com/login",
          requiresConsent: false,
          acceptsCallback: true,
          callbackKind,
        },
      });
      expect(providerAuthCallbackKind("claudeAgent", decoded.interaction)).toBe(callbackKind);
      expect(providerAuthCallbackKind("codex", decoded.interaction)).toBe(callbackKind);
    },
  );

  it("refuses sign-in URLs that are not web pages", () => {
    const state = {
      instanceId: "cursor",
      phase: "waiting",
      flowId: "flow",
      authorizationUrl: null,
      expiresAt: null,
      message: null,
    };
    const script = "javascript:alert(document.domain)";
    expect(
      decodeState({
        ...state,
        interaction: { type: "browser", id: "b", url: script, requiresConsent: true },
      }),
    ).toEqual(state);
    expect(
      decodeState({
        ...state,
        interaction: { type: "deviceCode", id: "d", url: script, userCode: "ABCD" },
      }),
    ).toEqual(state);
    expect(() => decodeState({ ...state, authorizationUrl: script })).toThrow();
    expect(
      decodeState({ ...state, authorizationUrl: "https://cursor.com/login" }).authorizationUrl,
    ).toBe("https://cursor.com/login");
  });
});

describe("Codex callback handoff", () => {
  it("accepts CLI authorization alongside registered clients", () => {
    const decode = Schema.decodeUnknownSync(ChatGptReconnectProfile);
    const cli = {
      kind: "codexCallback",
      flowId: "flow",
      authorizationUrl: "https://auth.openai.com/oauth/authorize",
    };
    expect(decode(cli)).toEqual(cli);
    expect(decode({ clientId: "oaiapp_test" })).toEqual({ clientId: "oaiapp_test" });
    expect(() => decode({ ...cli, authorizationUrl: "javascript:void(0)" })).toThrow();
  });

  it("requires a bounded callback bound to a flow", () => {
    const decode = Schema.decodeUnknownSync(ChatGptHandoffState);
    const profile = { kind: "codexCallback", flowId: "flow", query: "state=s&code=c" };
    const state = { phase: "finished", profile };
    expect(decode(state)).toEqual(state);
    expect(() => decode({ ...state, profile: { ...profile, flowId: "" } })).toThrow();
    expect(() => decode({ ...state, profile: { ...profile, query: "x".repeat(16385) } })).toThrow();
  });
});
