import { describe, expect, it } from "vite-plus/test";

import {
  APP_ID,
  BRAND_NAME,
  CLI_BIN_NAME,
  HOME_DIR_NAME,
  LINUX_DESKTOP_NAME,
  REPOSITORY_URL,
  URL_SCHEME,
} from "./brand.ts";
import { CLI_COMMAND_NAME, CLI_RELEASES_PAGE_URL, CLI_RELEASE_REPOSITORY } from "./cliRelease.ts";

const UPSTREAM = { scheme: "t3code", homeDir: ".t3", cli: "t3", appId: "com.t3tools.t3code" };

describe("brand", () => {
  it("names a link scheme RFC 3986 accepts, apart from upstream's", () => {
    expect(URL_SCHEME).toMatch(/^[a-z][a-z0-9+.-]*$/);
    expect(URL_SCHEME).not.toBe(UPSTREAM.scheme);
    expect(new URL(`${URL_SCHEME}://app`).protocol).toBe(`${URL_SCHEME}:`);
  });

  it("keeps data in one hidden folder of its own under the home directory", () => {
    expect(HOME_DIR_NAME).toMatch(/^\.[A-Za-z0-9][A-Za-z0-9._-]*$/);
    expect(HOME_DIR_NAME).not.toBe(UPSTREAM.homeDir);
  });

  it("names a CLI executable that is a plain file name, apart from upstream's", () => {
    expect(CLI_BIN_NAME).toMatch(/^[a-z0-9][a-z0-9-]*$/);
    expect(CLI_BIN_NAME).not.toBe(UPSTREAM.cli);
    expect(CLI_COMMAND_NAME).toBe(CLI_BIN_NAME);
  });

  it("uses one reverse-DNS app id, spelled in Linux desktop-entry case on Linux", () => {
    expect(APP_ID).toMatch(/^[a-z][a-z0-9-]*(\.[a-z0-9][a-z0-9-]*)+$/);
    expect(APP_ID).not.toBe(UPSTREAM.appId);
    expect(LINUX_DESKTOP_NAME.toLowerCase()).toBe(APP_ID);
  });

  it("downloads releases from the GitHub repository it names", () => {
    const url = new URL(REPOSITORY_URL);
    expect(url.protocol).toBe("https:");
    expect(url.hostname).toBe("github.com");
    expect(CLI_RELEASE_REPOSITORY).toMatch(/^[\w.-]+\/[\w.-]+$/);
    expect(`https://github.com/${CLI_RELEASE_REPOSITORY}`).toBe(REPOSITORY_URL);
    expect(CLI_RELEASES_PAGE_URL).toBe(`${REPOSITORY_URL}/releases`);
  });

  it("has a display name people can read", () => {
    expect(BRAND_NAME.trim()).toBe(BRAND_NAME);
    expect(BRAND_NAME).not.toMatch(/T3 Code/);
  });
});
