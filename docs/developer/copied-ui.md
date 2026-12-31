# Copied UI

The web UI (`apps/web`) and the client packages it needs are a hard fork of the Not3 Code Electron
fork. This repo owns them: edits go straight into the copied files. This repo no longer follows
upstream T3 Code (see "Upstream").

## Source

- Repository: `HernandoR/not3code`
- Commit: `a7d29e975eea70055ef1f30715e4f12065ffe3bc`
- Only files tracked by git at that commit were copied.
- The last full sync used T3 Code `d6af543d8fe027daae8034d1edc6daa10ba3768b` (v0.1.15).
  [0.1.18 compatibility](./t3-0.1.18.md) documents the subsequent hand-ported changes.

## What was copied

| Path                                                                                             | Notes                                                                    |
| ------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------ |
| `apps/web`                                                                                       | Without `vercel.ts` (hosted deployment config).                          |
| `packages/contracts`, `packages/shared`, `packages/client-runtime`                               | The UI's direct dependencies.                                            |
| `packages/provider-*`, `packages/secret-provider-*`, `packages/source-control-*`                 | The workspace closure that `apps/web` and `client-runtime` import.       |
| `packages/effect-acp`, `packages/issue-tracker-linear`                                           | Same closure.                                                            |
| `oxlint-plugin-t3code`                                                                           | Custom lint rules that `vp lint` loads.                                  |
| `scripts/lib/{public-config,tagged-source-version,third-party-licenses}.ts` and their tests      | Build helpers `apps/web/vite.config.ts` imports.                         |
| `scripts/lib/deviceToolVersions.json`                                                            | Moved here from the fork's `apps/server`; the licenses script reads it.  |
| `third-party-licenses/spdx`                                                                       | License templates the web build bundles into its notices.                |
| `native/libghostty-vt` (headers, `VERSION`, `LICENSE`)                                           | The terminal's WebAssembly build and its ABI tests read them.            |
| `tsconfig.base.json`, `tsconfig.effect.json`, `third-party-licenses.config.json`, `patches/*`    | Shared config. Only the patches for installed packages are kept.         |
| `pnpm-workspace.yaml` catalog, overrides and build settings, `pnpm-lock.yaml`                    | The lockfile pins the same versions the fork tested.                     |

## What was not copied

- `fork/`, `scripts/lib/fork/` and `scripts/fork-*`: the fork's rebrand-at-build tooling.
- `apps/server`, `apps/desktop`, `apps/mobile`, `apps/marketing`, `infra/`, `packages/ssh`.
  The server is Ferrum, bundled as a sidecar. The Tauri shell replaces the Electron desktop.
  The [iOS client](./ios-client.md) is a separate, selective port of mobile functionality.

## Brand

Everything the app calls itself lives in `packages/shared/src/brand.ts`: `BRAND_NAME`,
`CLI_BIN_NAME`, `URL_SCHEME`, `HOME_DIR_NAME`, `APP_ID`, `LINUX_DESKTOP_NAME` and
`REPOSITORY_URL`.

- User-visible copy in `apps/web/src`, `packages/client-runtime/src` and the shared copy modules
  reads `BRAND_NAME`. Translated strings are General Translation tagged templates with a `brand`
  variable (``gt`Restart ${{ brand: BRAND_NAME }}` ``); `<T>` text wraps it in `<Var>`. The CLI
  name is a `cli` variable read from `CLI_BIN_NAME`.
- Upstream's short name ("T3 home", "T3 server", "T3 team") maps to the full `BRAND_NAME`.
- The 11 catalogs in `apps/web/src/i18n/translations` come from upstream. After `gt generate`,
  each brand message has a new key; its translations were taken from upstream's message with the
  brand text replaced by the variable. `brandCatalogs.test.ts` fails when a catalog names
  upstream's product.
- Not brand, and left as they are: the `@t3tools/*` package scope, `T3CODE_*` environment
  variables, the "T3 Chat" and "T3 Connect" product names,
  `t3code:*` storage keys, translator `$context` notes, and the `t3code://pair` pairing link.
- Strings that the server or the wire protocol owns stay unbranded: `packages/contracts`
  (which cannot import `packages/shared`), `packages/*/src/server`, and the shared modules
  the server uses (`managedPolicyFile`, `otelEnvironment`, `relayClient`, `codexAuthCallback`,
  `themeCss`, `htmlRender`).

## What was cut

The app has no hosted relay (T3 Connect), no Clerk sign-in and no product telemetry upload.

- Build: the relay, Clerk and relay-trace `VITE_*` env reads and `define`s, and the fork's
  `vite-rebrand` plugin and env stripping. `scripts/lib/public-config.ts` only loads `.env` files.
- `apps/web/src/cloud` (except `dpop.ts` and `managedRelayLayer.ts`), `components/clerk`,
  `components/cloud` and `components/mcp`: sign-in shells, T3 Connect onboarding, linking,
  tunnels and account pages, the `/connect` and `/approve-agent` routes, the relay client
  install dialog, and the "Use in another app (MCP)" wizard, which needs a T3 Connect tunnel.
- Settings: the T3 Connect rows and their search entries, the Guest links Labs row, the
  privacy-policy row, and the webhook "held while offline" note.
- Settings, from the v0.1.15 sync: the T3 Connect devices section, its revoke dialog and the
  device approval toasts, the "Add T3 Connect" fallback route, the app-access suggestion after a
  clone, and upstream documentation links (the multiple-accounts FAQ, the workflows guide).
  Relay route and machine labels read "Relay"; with the disabled relay client they never show.
  Webhook address notes no longer suggest linking T3 Connect.
- Welcome page: the phone setup section and the usage-data notice.
- GitHub app sign-in: upstream's "T3 Code for GitHub" app. The GitHub definition declares no
  `appSignIn`, the `github_app_client_id` feature flag is gone, and so are the GitHub app server
  modules, the settings sign-in card, the app-access notice and the install toast. The generic
  `appSignIn` types and sign-in RPCs stay in `source-control-core` and `contracts`, unused, for a
  future owner-registered app.
- Runtime: the relay trace exporter. `client-runtime` still requires a relay client, so
  `apps/web/src/cloud/managedRelayLayer.ts` provides its disabled one (no relay URL).

The relay discovery and session plumbing inside `client-runtime` is still there. With the
disabled client it never lists a machine or opens a session, so its UI paths stay empty.

## The v0.1.15 sync

Every upstream change to the copied paths between `bc0f04da94` and `d6af543d` was merged, except
what "What was cut" lists. Notable for this repo:

- i18n moved to General Translation 12 (`gt-react`, `gt`, `gt-i18n`): messages are tagged
  templates, catalogs store keyed arrays, and Polish (`pl`) is a new catalog.
- `packages/provider-grok` is gone upstream and here.
- New desktop bridge members: `writeClipboardPng` is the `write_clipboard_png` Rust command,
  `preview.readArtifact` is refused like the other preview capture actions, and
  `releaseSshTunnelClaim` does nothing because the shell returns no tunnel claim. See
  `bridge-parity.md`.

## Upstream

- This repo no longer merges upstream T3 Code. There is no sync branch or sync script.
- The last full sync is T3 Code `d6af543d8fe027daae8034d1edc6daa10ba3768b` (v0.1.15).
  The [0.1.18 ports](./t3-0.1.18.md) keep the earlier remote server compatible.
  `SUPPORTED_SERVERS` accepts 0.1.15 and 0.1.18 with orchestration protocol 2.
- A wanted upstream feature is ported by hand as a new feature in this repo, with its own PR.
- The `vendor/t3code` branch is frozen as a historical record. Do not merge it, rebase it or
  push to it.
