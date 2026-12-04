/**
 * Everything the app calls itself. Copy, links, paths and ids read the brand from here, so
 * renaming the product means editing this file (and its Rust mirror in the Tauri shell).
 *
 * Names that refer to the upstream T3 project itself (the "T3 Chat" product, the `@t3tools/*`
 * package scope, `T3CODE_*` environment variables shared with the server) are not brand.
 */

/** Product name shown to people. */
export const BRAND_NAME = "Not3 Code";
/** The CLI executable and the command it installs. */
export const CLI_BIN_NAME = "not3";
/** Desktop link scheme, as in `not3code://`. */
export const URL_SCHEME = "not3code";
/** Data folder under the home directory. */
export const HOME_DIR_NAME = ".not3";
/** Desktop app id (macOS bundle id, Windows AppUserModelID). */
export const APP_ID = "io.github.hernandor.not3code";
/** Linux WM_CLASS and desktop-entry name. */
export const LINUX_DESKTOP_NAME = "io.github.hernandor.Not3Code";
export const REPOSITORY_URL = "https://github.com/HernandoR/not3code";
