import * as Bitbucket from "@t3tools/source-control-bitbucket/shared/definition";
import { makeSourceControlDefinitionRegistry } from "@t3tools/source-control-core/shared/definition";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";
import { describe, expect, it } from "vite-plus/test";

import { definition, settings } from "./definition.ts";
import { parseRepositoryPath } from "./repositoryAddress.ts";

const registry = makeSourceControlDefinitionRegistry([Bitbucket.definition, definition], {
  recognizeRemotesIn: [definition.kind, Bitbucket.definition.kind],
});
const sha = "abcdef0123".repeat(4);

describe("Bitbucket Data Center addresses", () => {
  it.each([
    ["https://bitbucket.acme.test/scm/web/shop.git", "bitbucket-data-center"],
    ["ssh://git@bitbucket.acme.test:7999/web/shop.git", "bitbucket-data-center"],
    ["git@bitbucket.org:web/shop.git", "bitbucket"],
    ["https://bitbucket.acme.test/web/shop.git", "bitbucket"],
    ["https://git.acme.test/scm/web/shop.git", "unknown"],
  ])("recognizes %s as %s", (remote, kind) => {
    expect(registry.recognizeRemote(remote)?.kind).toBe(kind);
  });

  it("preserves the mount and HTTP port without persisting user info, queries or fragments", () => {
    const server = "https://bitbucket.example.test:8443/stash";
    const page =
      "https://user:pass@bitbucket.example.test:8443/stash/users/mo/repos/shop/browse?token=example#x";
    const clone = server + "/scm/~mo/shop.git";
    expect(registry.repositoryUrlFromPage(page)).toBe(clone);
    expect(registry.recognizeRemote(page)?.baseUrl).toBe(server);
    expect(definition.normalizeRepositoryInput(page)).toBe(clone);
    expect(
      definition.normalizeRepositoryInput("https://git.example.test/scm/%7Emo/shop.git?x=1"),
    ).toBe("https://git.example.test/scm/~mo/shop.git");
    expect(
      definition.normalizeRepositoryInput(
        "ssh://git:pass@bitbucket.example.test:7999/web/shop.git?x=1",
      ),
    ).toBe("ssh://git@bitbucket.example.test:7999/web/shop.git");
    expect(definition.normalizeRepositoryInput("WEB/shop")).toBe("WEB/shop");
    expect(definition.normalizeRepositoryInput("git@bitbucket.example.test:web/shop.git")).toBe(
      "git@bitbucket.example.test:web/shop.git",
    );
    expect(definition.normalizeRepositoryInput("https://alice:pass@")).toBeNull();
    expect(definition.normalizeRepositoryInput("ftp://alice:pass@server.test/WEB/shop")).toBeNull();
    expect(registry.repositoryUrlFromPage("https://git.example.test/scm/web/shop.git")).toBeNull();
  });

  it("matches HTTP, web and SSH repository spellings without claiming an unrelated scm group", () => {
    for (const path of ["stash/projects/WEB/repos/shop", "stash/scm/web/shop", "web/shop"]) {
      expect(registry.canonicalRepositoryKey("bitbucket.acme.test/" + path)).toBe(
        "bitbucket.acme.test/web/shop",
      );
    }
    expect(registry.canonicalRepositoryKey("git.acme.test/scm/web/shop")).toBe(
      "git.acme.test/scm/web/shop",
    );
    for (const input of ["../repo", "WEB/..", "~./repo", "users/mo/repos/%2f", "scm/%xx/shop"]) {
      expect(parseRepositoryPath(input)).toBeNull();
    }
  });

  it("links commits under the resolved repository and matches the exact server port", () => {
    const webUrl = "https://git.acme.test:8443/stash/projects/WEB/repos/shop";
    const remoteUrl = "ssh://git@git.acme.test:7999/WEB/shop.git";
    const page = webUrl + "/commits/" + sha;
    expect(
      definition.commitUrl({
        host: "git.acme.test",
        repository: "WEB/shop",
        remoteUrl,
        webUrl: webUrl + "/browse?x=1",
        sha: sha.toUpperCase(),
      }),
    ).toBe(page);
    const parsed = registry.parseCommitUrl(page);
    expect(parsed?.link).toEqual({
      host: "git.acme.test",
      authority: "git.acme.test:8443",
      repository: "web/shop",
      sha,
    });
    const identity = {
      canonicalKey: "git.acme.test/web/shop",
      displayName: "WEB/shop",
      locator: { source: "git-remote" as const, remoteName: "origin", remoteUrl },
      webUrl,
    };
    expect(definition.isChangeRequestInRepository(identity, parsed!.link)).toBe(true);
    expect(
      definition.isChangeRequestInRepository(identity, {
        ...parsed!.link,
        authority: "git.acme.test:9443",
      }),
    ).toBe(false);
    expect(registry.parseCommitUrl(page.slice(0, -1))).toBeNull();
  });

  it("offers lookup and clone only", () => {
    expect(definition.repositoryOnly).toBe(true);
    expect(definition.newRepositoryOwner()).toBeNull();
    expect(definition.issueScope()).toBeNull();
    expect(definition.changeRequestActions.size).toBe(0);
    expect(definition.canReadChangeRequestOnHost()).toBe(false);
    expect(
      registry.parseChangeRequestUrl(
        "https://bitbucket.acme.test/projects/WEB/repos/shop/pull-requests/7",
      ),
    ).toBeNull();
  });
});

describe("Bitbucket Data Center settings", () => {
  const read = Schema.decodeUnknownOption(settings);
  const reference = { provider: "vault", reference: "work/bitbucket" };
  it("allows secret references, bare hosts and local development loopback IPs", () => {
    expect(Option.getOrNull(read({}))).toEqual({ serverUrl: "", accessToken: "" });
    for (const serverUrl of [
      "bitbucket.acme.test:8443/stash",
      "https://git.acme.test",
      "http://127.0.0.1:7990",
      "http://[::1]:7990",
    ]) {
      expect(Option.getOrNull(read({ serverUrl, accessToken: reference }))).toEqual({
        serverUrl,
        accessToken: reference,
      });
    }
  });

  it.each([
    "http://git.acme.test",
    "http://localhost",
    "https:/git.acme.test",
    "https:///git.acme.test",
    "//git.acme.test",
    "https://bitbucket.org",
    "https://ssh.bitbucket.org",
    "ftp://git.acme.test",
    "https://alice:password@git.acme.test",
    "https://git.acme.test/?token=x",
    "https://git.acme.test/#example",
    "git.acme.test/a/../b",
    "git.acme.test/%2fsecret",
  ])("does not save an unsafe server URL (%s)", (serverUrl) => {
    expect(Option.isNone(read({ serverUrl }))).toBe(true);
    expect(definition.settingsPatch({}, { serverUrl })).toEqual({});
  });

  it("clears the old credential in the same patch when the server or mount changes", () => {
    const saved = { serverUrl: "https://git.acme.test/stash", accessToken: reference };
    expect(definition.settingsPatch(saved, { serverUrl: "git.acme.test/stash/" })).toEqual({
      serverUrl: saved.serverUrl,
    });
    for (const serverUrl of ["https://other.acme.test/stash", "https://git.acme.test/other", ""]) {
      expect(definition.settingsPatch(saved, { serverUrl })).toEqual({
        serverUrl,
        accessToken: "",
      });
    }
  });

  it("binds token changes to the displayed server even when another client edited it", () => {
    const serverUrl = "https://git.acme.test/stash";
    for (const accessToken of [reference, "replacement-token", ""]) {
      expect(definition.settingsPatch({ serverUrl }, { accessToken })).toEqual({
        serverUrl,
        accessToken,
      });
    }
    expect(definition.settingsPatch({}, { accessToken: reference })).toEqual({});
    expect(
      definition.settingsPatch({ serverUrl: "http://unsafe.test" }, { accessToken: reference }),
    ).toEqual({});
  });
});
