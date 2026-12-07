// One `@hernandor/not3-<os>-<cpu>` package per row (scripts/assemble-npm.ts). `os`/`cpu` are Node's
// process.platform/process.arch names, as in npm's `os`/`cpu` fields; `target` is the Rust triple
// the release builds. Linux uses the static musl builds so the binary runs on any distribution.

/** @typedef {{ os: string, cpu: string, target: string }} Platform */

/** @type {ReadonlyArray<Platform>} */
export const PLATFORMS = [
  { os: "darwin", cpu: "arm64", target: "aarch64-apple-darwin" },
  { os: "darwin", cpu: "x64", target: "x86_64-apple-darwin" },
  { os: "linux", cpu: "arm64", target: "aarch64-unknown-linux-musl" },
  { os: "linux", cpu: "x64", target: "x86_64-unknown-linux-musl" },
  { os: "win32", cpu: "x64", target: "x86_64-pc-windows-msvc" },
];

export const PLATFORM_SCOPE = "@hernandor";

/** @param {Platform} platform */
export const platformPackageName = (platform) =>
  `${PLATFORM_SCOPE}/not3-${platform.os}-${platform.cpu}`;

/** The binary's path inside its platform package. @param {Platform} platform */
export const platformBinaryPath = (platform) =>
  platform.os === "win32" ? "bin/not3code-server.exe" : "bin/not3code-server";

/**
 * @param {string} os
 * @param {string} cpu
 * @returns {Platform | undefined}
 */
export const findPlatform = (os, cpu) => PLATFORMS.find((p) => p.os === os && p.cpu === cpu);

export const supportedPlatformsText = () =>
  PLATFORMS.map((p) => `  ${p.os}-${p.cpu}  (${platformPackageName(p)})`).join("\n");

// Finds the Ferrum binary for `os`/`cpu`. `resolvePackageJson(id)` returns an installed package's
// package.json path and throws when it is not installed. Returns { ok, binary } or { ok, message }.
export function resolveBinary(os, cpu, resolvePackageJson) {
  const platform = findPlatform(os, cpu);
  if (!platform) {
    return {
      ok: false,
      message: `not3code does not support ${os}-${cpu}. Supported platforms:\n${supportedPlatformsText()}`,
    };
  }
  const name = platformPackageName(platform);
  let packageJson;
  try {
    packageJson = resolvePackageJson(`${name}/package.json`);
  } catch {
    return {
      ok: false,
      message:
        `not3code could not find ${name}, the package that holds the server binary for ${os}-${cpu}.\n` +
        "npm installs it as an optional dependency; reinstall not3code without --no-optional or\n" +
        "--omit=optional. Supported platforms:\n" +
        supportedPlatformsText(),
    };
  }
  const dir = packageJson.slice(0, -"package.json".length);
  return { ok: true, binary: `${dir}${platformBinaryPath(platform)}` };
}
