# Copied UI

The web UI (`apps/web`) and the client packages it needs are a hard fork of the Not3 Code Electron
fork. This repo owns them now: there is no upstream sync, and edits go straight into the copied
files.

## Source

- Repository: `HernandoR/not3code`
- Commit: `a7d29e975eea70055ef1f30715e4f12065ffe3bc`
- Only files tracked by git at that commit were copied.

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

## Brand

Everything the app calls itself lives in `packages/shared/src/brand.ts`: `BRAND_NAME`,
`CLI_BIN_NAME`, `URL_SCHEME`, `HOME_DIR_NAME`, `APP_ID`, `LINUX_DESKTOP_NAME` and
`REPOSITORY_URL`.

- User-visible copy in `apps/web/src`, `packages/client-runtime/src` and the shared copy modules
  reads `BRAND_NAME`. Translated strings are ICU messages with a `{brand}` argument
  (`gt("Restart {brand}", { brand: BRAND_NAME })`); `<T>` text wraps it in `<Var>`.
- Upstream's short name ("T3 home", "T3 server") maps to the full `BRAND_NAME`.
- The 10 catalogs in `apps/web/src/i18n/translations` were migrated once: each brand message got
  its new key, and its translations had the brand replaced with `{brand}`.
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
