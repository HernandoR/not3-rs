import { describe, expect, it } from "vite-plus/test";

import { type BootErrorEnvironment, buildErrorReport } from "./bootError";

const environment: BootErrorEnvironment = {
  version: "0.1.3-nightly.20261026.3707",
  channel: "nightly",
  surface: "web",
  platform: "MacIntel",
  userAgent: "Test",
  time: "2026-10-26T00:00:00.000Z",
};

describe("buildErrorReport", () => {
  it("removes header values and userinfo from the stack and each cause, keeping frame locations", () => {
    const cause = new Error("Proxy-Authorization: Basic SECRET");
    cause.stack = "    at request (//name:SECRET@private.test/request.js:8:3)";
    const error = new Error("Authorization: Bearer SECRET", { cause });
    error.stack =
      "    at connect (https://name:p(SECRET)@private.test/client.js?token=SECRET:10:5)";
    const report = buildErrorReport(error, environment);
    expect(report).not.toContain("SECRET");
    expect(report).not.toContain("private.test");
    expect(report).toContain("Authorization: [redacted]");
    expect(report).toContain("at connect (/client.js:10:5)");
    expect(report).toContain("Caused by: Error: Proxy-Authorization: [redacted]");
    expect(report).toContain("at request (/request.js:8:3)");
  });

  it.each([
    "Bearer SECRET",
    "Basic SECRET==",
    'Bearer "SECRET"',
    "--access-token SECRET",
    "Authentication: Token SECRET",
    "X-API-Key: SECRET",
    "Cookie: session=SECRET; csrf=SECRET",
    "Set-Cookie: id=SECRET; HttpOnly",
    "OPENAI_API_KEY=SECRET",
    "client_secret = 'has spaces SECRET'",
    "secret_key=SECRET",
    "accessToken: SECRET",
    "password=SECRET",
    "wsTicket=SECRET",
    "dpop=SECRET",
    '{"refresh_token":"SECRET"}',
    { headers: { authorization: "Digest secret=SECRET,nonce=SECRET" } },
    { clientSecret: 'an escaped " quote and SECRET' },
  ])("masks sensitive fields in text and structured exceptions (%#)", (input) => {
    const report = buildErrorReport(input, environment);
    expect(report).not.toContain("SECRET");
    expect(report).toContain("[redacted]");
  });

  it("drops URL credentials and complete fragments while preserving local stack paths", () => {
    const report = buildErrorReport(
      [
        "Fetch failed at https://private.test/assets?a=one(SECRET)",
        'Fetch failed at /connect?token="SECRET"',
        "Connection failed for dev:SECRET@private.test:8000/socket",
        "    at apply (/Users/test/src/auth:12:7)",
      ].join("\n"),
      environment,
    );
    expect(report).not.toContain("SECRET");
    expect(report).not.toContain("private.test");
    expect(report).toContain("at apply (/Users/test/src/auth:12:7)");
  });

  it("redacts recognizable bare credentials, private key blocks and metadata", () => {
    const keys = [
      "sk-proj-testSECRET",
      "sk-ant-api03-testSECRET",
      "ghp_testSECRET",
      "github_pat_testSECRET",
      "glpat-testSECRET",
      "xoxb-testSECRET",
      "AIzaTestSECRET",
      "AKIAtestSECRET",
      "npm_testSECRET",
      "hf_testSECRET",
      "eyJabc.eyJSECRET.testSECRET",
      "-----BEGIN OPENSSH PRIVATE KEY-----\nSECRET\n-----END OPENSSH PRIVATE KEY-----",
    ];
    const report = buildErrorReport(keys.join("\n"), {
      ...environment,
      userAgent: "Browser/1.0 Bearer SECRET",
    });
    expect(report).not.toContain("SECRET");
    expect(report.match(/\[redacted\]/gu)).toHaveLength(keys.length + 1);
    expect(report).toContain("User agent: Browser/1.0");
  });

  it("drops incomplete private keys, and still bounds long exceptions", () => {
    const report = buildErrorReport("-----BEGIN PRIVATE KEY-----\nSECRET", environment);
    expect(report).not.toContain("SECRET");
    const long = buildErrorReport("a".repeat(5999) + "😀" + "?".repeat(100_000), environment);
    expect(long).toContain("a\n[truncated]");
    expect(long).not.toMatch(/[\uD800-\uDFFF]/u);
  });

  it("drops hosts and tokens from URLs in the error", () => {
    const error = new TypeError(
      "Failed to fetch dynamically imported module: http://studio.tail1234.ts.net:3773/assets/a.js?pair=SECRET#token=SECRET",
      {
        cause: new Error(
          "ws://studio.tail1234.ts.net:3773/ws?token=SECRET closed, main-a.js?sig=SECRET",
        ),
      },
    );
    error.stack = `TypeError: ${error.message}\n    at http://studio.tail1234.ts.net:3773/src/main.tsx?t=1:10:5`;
    const report = buildErrorReport(error, environment);
    expect(report).not.toContain("SECRET");
    expect(report).not.toContain("tail1234");
    expect(report).toContain("module: /assets/a.js\n    at /src/main.tsx:10:5");
    expect(report).toContain("Caused by: Error: /ws closed, main-a.js");
    expect(report).toContain("Version: 0.1.3-nightly.20261026.3707");
  });
});
