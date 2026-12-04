---
title: Not3 Code Tauri Client - Plan
type: feat
date: 2026-12-03
topic: not3-tauri-client
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Not3 Code Tauri Client - Plan

## Goal Capsule

- **Objective:** Not3 Code desktop users run a client with no Electron and no TypeScript server. Their threads and projects carry over, and so do the desktop features they rely on today. The exceptions are macOS dictation and the Hyprland/KDE screenshot helpers, which return in a later release.
- **Means:** a Tauri v2 shell written in Rust, a one-time copy of Not3's React UI, and a pinned Ferrum binary as the local server (Key Decisions; KTD1–KTD4, KTD6).
- **Product authority:** this Product Contract, owned by the repository owner. The server is out of scope: Ferrum (`ttulttul/Ferrum`) is reused as-is. On product behavior the R-IDs win. On mechanism the KTDs win. Units override neither.
- **Stop conditions:** stop and report if the M0 gate (U4) finds a Ferrum gap that breaks a core flow with no UI-side fix. Also stop if a session-settled decision proves infeasible, for example if Ferrum cannot open `~/.not3` at the pinned migration, or if the copied UI cannot build under pnpm without rewriting its manifests.
- **Execution profile:** Deep. There are two PRs. PR A, in this repo, carries U1–U18. PR B, in the fork repo `HernandoR/not3code`, carries U19. Units run in milestone order M0 → M1 → M2 (R22–R24). Commits are made only when the user asks (AGENTS.md rule 9). Dev servers and GUI runs are started by the user, who reports back (AGENTS.md rule 8).
- **Finishing:** `ce-work` implements and verifies locally, then hands off to the standard review-and-PR flow.
- **Open blockers:** none. The M0 gate is an in-work decision recorded under Open Questions.

---

## Product Contract

### Summary

A Tauri v2 desktop app for macOS, Windows and Linux replaces Electron Not3 Code in place on the same `~/.not3` data. It runs Not3's React UI, copied once and owned here from then on. It bundles a pinned Ferrum as a local sidecar, pushes that same Ferrum to SSH and WSL hosts, and still connects to other remote servers that speak the supported contract (R12). Delivery first proves the copied UI against Ferrum in a plain browser (M0), then builds the core shell (M1), then adds remote, exposure, sign-in and preview (M2).

### Problem Frame

Not3 Code is a thin fork of T3 Code. Its desktop client is an Electron main process (about 50k lines of TS) that starts a bundled TypeScript server and serves a React UI (about 436k lines of TS together with `client-runtime`). The owner wants a Rust-native client they control, without carrying Electron or the Node server.

Ferrum already ports the T3 server to Rust and pins upstream `t3code@2e830d77` (v0.1.13). The fork and that pin share a merge base (`bc0f04da94`), and `packages/contracts` differs by one line between them, so today a client built from the fork speaks Ferrum's protocol. Ferrum has no client of its own and no typed contract crate. The missing piece is the client.

Upstream T3 Code ships 10 UI languages. The fork cut them to English and Simplified Chinese, and the owner wants them back. The fork README's "11" is a miscount: the catalogs in the tree are en, de, es, fr, ja, ko, pt-BR, ru, sv and zh.

### Actors

- A1. Desktop user: runs Not3 Code on macOS, Windows or Linux, and may already have Electron Not3 data in `~/.not3`.
- A2. Local Ferrum sidecar: the server the app starts and owns.
- A3. Remote server: the pinned Ferrum that the app installs over SSH or WSL, or an existing Ferrum or T3/Not3 TypeScript server reached over SSH, WSL, LAN or Tailscale.
- A4. Maintainer: bumps the pinned Ferrum release and ports protocol changes.

### Key Decisions

```mermaid
flowchart TB
  UI[Copied Not3 React UI] -->|DesktopBridge contract| Shell[Tauri shell in Rust]
  UI -->|WebSocket RPC + HTTP| Local[Pinned Ferrum sidecar]
  UI -->|WebSocket RPC + HTTP| Remote[Remote server: pinned Ferrum installed over SSH / WSL, or an adopted server]
  Shell -->|spawns with bootstrap credential| Local
  Shell -->|installs pinned Ferrum, or adopts| Remote
  Local --> Home[(~/.not3)]
  Local -->|headless Chromium| Preview[Agent preview automation]
```

- **Tauri shell, port the existing web UI.** Rust replaces the Electron main process, and the React UI comes over largely unchanged. Governs R1, R4, R8. (session-settled: user-directed — chosen over a rewritten React UI, a native Rust UI, and a Rust core with the GUI decided later: it is the fastest path to parity.)
- **Bundle Ferrum as a sidecar, keep remote connections.** Governs R2, R3. (session-settled: user-directed — chosen over a connect-only client and linking Ferrum as a library: it works offline out of the box, and Ferrum exposes no public crate.)
- **SSH and WSL launches install the bundled Ferrum pin.** Remote and local servers then always match the supported protocol, and no TypeScript server pipeline survives. Governs R3. (session-settled: user-approved — chosen over installing the fork's `not3` TypeScript server archive: that archive is keyed to the Electron app version and would keep a TS release pipeline alive.)
- **Desktop now, mobile later.** Governs R1. (session-settled: user-directed — chosen over desktop only and over desktop plus Tauri mobile: the Expo app stays as it is, and v1 avoids choices that would block Tauri mobile later.)
- **Copy the UI once, then diverge.** No upstream sync after the copy. Governs R8. (session-settled: user-directed — chosen over syncing upstream and over pinning to Ferrum's version: full ownership of the code is worth giving up upstream merges.)
- **Copy from the fork's HEAD, not from Ferrum's pin.** This keeps Not3's identity and removals. Governs R8, R9. (session-settled: user-approved — chosen over copying at Ferrum's pin `2e830d77`: the contracts differ by one line, so nothing is lost.)
- **Pin Ferrum and bump it on purpose.** Each bump is its own task. Governs R12, R13. (session-settled: user-directed — chosen over keeping the contracts synced and over freezing both: compatibility stays explicit without giving up newer server features.)
- **Replace Electron Not3 in place and reuse `~/.not3`.** Governs R14–R20. (session-settled: user-directed — chosen over a side-by-side install with its own data dir or with a shared one: users keep their threads and projects.)
- **Electron's encrypted saved connections are not decrypted.** The app imports their non-secret entries, and users re-enter credentials once. Governs R16, R17. (session-settled: user-approved — chosen over reimplementing Chromium's OS-keyed encryption to import tokens: that is per-platform work, and sharing files would let either app overwrite the other's.)
- **v1 includes SSH/WSL, provider sign-in and the preview browser on top of the core shell.** Governs R4, R5. (session-settled: user-directed — chosen over a smaller v1; dictation and screenshot helpers are deferred.)
- **Agent preview automation runs on Ferrum's headless Chromium.** The in-app system webview is for the user's own browsing only. Governs R5. (session-settled: user-approved — chosen over driving the system webview: WebKit on macOS and Linux exposes no Chrome DevTools Protocol, which agent automation needs.)
- **Upstream's 10 languages.** Governs R11. (session-settled: user-directed — chosen over adding Arabic or another 11th language: the catalogs exist, so no new translation work is needed.)
- **Ferrum first, then the shell.** Governs R22–R24. (session-settled: user-directed — chosen over building the shell first with stubs and over a big-bang port: UI↔Ferrum gaps show up before any shell bugs can hide them.)
- **v1 keeps the copied UI's internals.** These are Effect, gt-i18n and base-ui. Reworking toward this template's patterns (react-i18next, shadcn, the RTL setup) is deferred, and the template's demo app and its en/ar/fr strings are replaced. (session-settled: user-approved — chosen over refactoring during the port: v1 is about parity, not restructuring.)
- **Hard fork: brand constants replace the fork's patch layer.** The copied code is refactored to read its brand from constants such as `BRAND_NAME` and `CLI_BIN_NAME`, and the fork's rebrand plugin, `FORK(...)` hooks and sync tooling are dropped. This is the one refactor allowed during the port. Governs R8, R10. (session-settled: user-directed — chosen over baking the fork's regex rebrand into the copied sources: the copy is a hard fork, so the code is refactored to fit this project's needs instead of carrying patch machinery.)
- **The repo switches from npm to pnpm.** The copied manifests rely on pnpm's catalogs, workspace protocol and patched dependencies, which npm cannot resolve. The switch uses the template's `/change-package-manager pnpm`. (session-settled: user-approved — chosen over rewriting every copied manifest for npm: that adds churn to code that should arrive unchanged.)
- **The supported server range is the 0.1.13 contract only.** Ferrum implements only that contract, and every Ferrum build reports `serverVersion` 0.1.13, so builds are not told apart. Governs R12, R13. (session-settled: user-directed — chosen over requiring a distinct Ferrum build id before R12 can be enforced: Ferrum supports only 0.1.13 for now, and the owner accepts that.)

### Requirements

**Platform and shell**

- R1. A Tauri v2 desktop app for macOS, Windows and Linux replaces the Electron Not3 Code desktop app.
- R2. The app ships a pinned Ferrum release, starts it as a local sidecar with a bootstrap credential, and stops it when the app quits.
- R3. The app reaches remote environments as Electron Not3 does today. SSH and WSL launches install the pinned Ferrum the app bundles, built for Linux x64 and arm64. The app also adopts existing servers and exposes the local server on the LAN or over Tailscale.
- R4. The shell implements the `DesktopBridge` contract that the copied UI calls. v1 covers the core groups (windows and menus, local environment, client settings, connection catalog, web links, file drag, notification badge, CLI command, app activation, auto-update) plus SSH environment, WSL, server exposure, provider sign-in and the preview browser.
- R5. On every platform, the agent's preview automation (navigation, input, script evaluation, screenshots and screencast) runs through Ferrum's server-side headless Chromium, and the in-app webview is used only for the user's own browsing.
- R6. Preview pages are untrusted. They get no `DesktopBridge` or Tauri command access, and the element-pick message is their only channel to the app. The main UI's permissions are scoped to its own webview, not to the window.
- R7. Bridge capabilities outside v1 (macOS dictation, the Hyprland/KDE screenshot helpers) report themselves unavailable, so the UI hides those features instead of failing.

**UI and identity**

- R8. The UI is a one-time copy of the not3code fork's web UI and the client packages it depends on, taken from the fork's HEAD and owned in this repo from then on. The copy is a hard fork. The fork's patch layer is not carried forward: the build-time rebrand (`scripts/lib/fork/vite-rebrand.ts`), the `FORK(...)` hooks, `fork/` and its sync and guard scripts. Brand identity (product name, CLI binary name, link scheme, data folder, app id) comes from named constants that the copied code imports, and all 10 catalogs are migrated once to match.
- R9. Not3's removals stay removed: no T3 Connect relay, no product usage events, no agent feedback upload. Ferrum's relay features are never shown in the client, and the user's own OpenTelemetry endpoint keeps working.
- R10. The app keeps the Not3 Code name, the `≠3` mark and the `not3code://` link scheme.
- R11. The UI offers the 10 upstream languages: en, de, es, fr, ja, ko, pt-BR, ru, sv and zh.

**Server compatibility**

- R12. When the app connects to any server, local or remote, it checks both the orchestration protocol version and the server's build version against the range the last M0-style run verified. It does not operate against a server outside that range.
- R13. A server outside the supported range gets a clear "incompatible server" message that names both versions.

**Data and coexistence**

- R14. The app uses `~/.not3` as its data directory, so the threads, projects and server-side settings of an existing Electron Not3 install carry over.
- R15. Before Ferrum first opens a `~/.not3` that already holds Electron data, the app copies the database to a dated backup inside `~/.not3` and tells the user where it is.
- R16. On first run, the app imports once: Electron Not3's client settings, the non-secret entries of its saved remote environments, and its composer drafts and prompt stash.
- R17. The app keeps its own connection catalog and saved-environment files and never writes Electron's. It stores remote credentials only in the OS credential store (Keychain, DPAPI, libsecret), and when none is available it does not persist them.
- R18. When `~/.not3` holds a database at a migration level the pinned Ferrum cannot open, older or newer, the app changes no data and names both versions and the exact Electron Not3 release that matches the pin.
- R19. When another server already owns `~/.not3`, for example a running Electron Not3, the app does not start a second server and tells the user why.
- R20. Until v1 ships, no Electron Not3 release moves the database migration level past the pinned Ferrum's level. Fork upstream syncs that would do so wait for a matching Ferrum bump.

**Updates**

- R21. The app updates itself from this project's releases.

**Delivery sequence**

- R22. M0: the copied UI runs in a browser against a Ferrum that serves the static build, with no Tauri shell. The core user flows are exercised, and the UI↔Ferrum gaps are listed and attributed to the UI or to Ferrum.
- R23. M1: the Tauri app runs with the core bridge groups (R4) and the bundled sidecar (R2).
- R24. M2: SSH, WSL, server exposure, provider sign-in and the preview browser are added. v1 ships when M2 is done on all three desktop platforms.

### Key Flows

- F1. First launch on a machine that has Electron Not3 data
  - **Trigger:** A1 opens the Tauri app for the first time.
  - **Actors:** A1, A2
  - **Steps:** The app checks home ownership (R19) and the database migration level (R18). It backs up the database (R15), imports Electron state (R16), starts Ferrum on `~/.not3` (R2, R14), and the UI shows the existing threads. Saved remote environments appear without credentials until A1 re-enters them (R17).
  - **Outcome:** A1 continues where they left off in Electron.
- F2. Connecting to a remote server
  - **Trigger:** A1 picks an SSH, WSL or LAN environment.
  - **Actors:** A1, A3
  - **Steps:** The shell installs the pinned Ferrum or adopts an existing server (R3). The UI checks the server's versions (R12) and then connects, or shows the incompatible-server message (R13).
  - **Outcome:** A1 works remotely, or knows exactly why they cannot.
- F3. Bumping Ferrum
  - **Trigger:** A newer Ferrum release tracks a newer upstream protocol.
  - **Actors:** A4
  - **Steps:** A4 ports the protocol changes into the copied contracts and UI, re-runs the M0-style checks against the new Ferrum, widens the supported range (R12), then updates the pin for the sidecar and for remote installs.
  - **Outcome:** The release ships a client and servers that agree (R12).

### Acceptance Examples

- AE1. **Covers R18.** Given a `~/.not3` whose database is at a migration level the pinned Ferrum cannot open, older or newer, when the app starts, then Ferrum is not started against it, and the message names both levels and the exact Electron Not3 release to use.
- AE2. **Covers R19.** Given that Electron Not3 is running and owns `~/.not3`, when the Tauri app starts, then it starts no second server and says that Electron Not3 holds the data.
- AE3. **Covers R12, R13.** Given a remote TypeScript server that reports protocol 2 but a build newer than the verified range, when A1 connects, then no RPC traffic beyond discovery happens, and the message names both versions.
- AE4. **Covers R7.** Given Linux on Hyprland, when A1 opens a screen that offers screenshot capture, then the control is absent or disabled. It never errors.
- AE5. **Covers R16.** Given Electron state that was already imported, when the app starts again, then nothing is re-imported, and later changes in Electron do not carry over.
- AE6. **Covers R15.** Given a `~/.not3` with Electron data and no earlier Tauri launch, when the app starts, then a dated database backup exists inside `~/.not3` before Ferrum opens the database, and the user is told its location.
- AE7. **Covers R17.** Given a Linux machine with no libsecret service, when A1 enters an SSH environment's credentials, then the connection works for the session and no credential is written to disk.

### Success Criteria

- An Electron Not3 user switches to the Tauri app and sees all their threads and projects. The only manual steps are re-entering remote credentials (R17) and, when R18 applies, running the named Electron release once.
- On macOS, Windows and Linux, every bridge capability in v1 (R4) works as it does in Electron Not3. For the preview browser this means the agent's preview tools work through R5 and user browsing works in the system webview; matching Chromium's rendering is not required.
- The M0 gap list (R22) ends with every gap fixed, accepted, or reported upstream to Ferrum.

### Scope Boundaries

**Deferred for later**

- Tauri mobile builds. The Expo app is not changed in v1, and its compatibility with Ferrum is unverified.
- macOS dictation and the Hyprland/KDE screenshot helpers.
- Reworking the copied UI toward this template's patterns, and Arabic/RTL or any 11th language.

**Outside this product's identity**

- The T3 Connect relay and hosted tunnel, product telemetry, and feedback upload.

**Not this work**

- Reimplementing or changing the server. Ferrum gaps are reported or contributed upstream.
- Syncing the copied UI with upstream T3 Code after the copy.
- Retiring Electron Not3 before v1. It stays the release until then, bounded by R20.

**Considered and not built**

- A Ferrum build-id check. Ferrum reports a fixed `serverVersion`, and the owner accepted the 0.1.13-only range (Key Decisions). Reconsider when Ferrum exposes a build id or supports a second contract.
- Remote installs for musl-incompatible platforms, armv7, and macOS remotes. R3 names Linux x64/arm64 only. A refused platform gets a named message (U15). Reconsider if users report such hosts.
- A crash-loop watchdog beyond the bounded restart in KTD7. The user sees the error screen with the log path, which is enough to act on.
- Migrating Electron installs through Electron's updater. electron-updater cannot deliver a Tauri build (KTD14). Users reinstall.

#### Deferred to Follow-Up Work

- A final Electron Not3 release whose update notice points users to the Tauri download. This is fork-side release work, done when v1 ships.
- Upstream Ferrum asks: a build id in the descriptor, a parent-liveness fd so the server exits when the app dies (stdin cannot serve, because it carries the bootstrap), and a CLI pairing command. U4 files them with the gap list.

### Dependencies / Assumptions

- Ferrum is alpha (created 2026-11-19; README: "Expect breaking changes, incomplete features, and data loss"). It is MIT-licensed, though GitHub reports the license as NOASSERTION. It has no tagged releases yet.
- v1 parity is bounded by Ferrum. Its README lists known gaps: Cursor cannot run turns; provider extras such as subagents, `/compact` and forks are missing; Claude workflow tasks don't run; desktop power reports aren't received. It also lists 101 expected-failing provider-turn checks.
- Ferrum's CI and installer cover Linux and macOS only, so Windows server defects may first appear at M1 or M2.
- The in-app webview is the system webview: WebKit on macOS and Linux, WebView2 on Windows. Ferrum's headless Chromium launcher (`src/preview_browser.rs`) is what R5 relies on; `src/preview_browser_host.rs` only holds host diagnostics.
- Unverified: the Expo mobile app works against Ferrum without changes.

### Outstanding Questions

**Resolve Before Planning**

- None.

**Resolved in planning**

- The questions deferred from the brainstorm are now answered by KTD4 (Ferrum pin and builds), KTD14 (bundle id and moving users), KTD12 (preview webview hosting), U2 (what the copy cuts), KTD5 and KTD13 (origin checks) and KTD6 (relay off).

**Open: gate inside the work**

- M0 gate: which Ferrum gaps block v1 and which ship as known limitations. U4 produces the gap list, and the owner decides each entry. A gap that breaks a core flow with no UI-side fix stops the work, per the Goal Capsule's stop conditions. Every other gap gates merging only, so M1 work may start while those decisions are pending.
- Preview parity (owner decision, from doc review): U18 makes three Electron preview features report unavailable, because the system webview has no equivalent: importing cookies from another browser, recording the preview, and user-initiated screenshots. The Success Criteria require v1 preview parity, and R7 covers only features outside v1. Either list these three under Deferred for later, or have U18 implement them (screenshots and recording are feasible through Ferrum's headless Chromium session). The plan defaults to deferral until the owner decides.

### Sources / Research

- not3code fork (`HernandoR/not3code` at `a7d29e975e`): `packages/contracts/src/ipc.ts:1112` (`DesktopBridge`), `apps/desktop/src/ipc/methods/` (18 IPC groups, about 107 methods), `apps/desktop/src/preload.ts:106-324` (six synchronous bridge getters and preload-only methods), `packages/client-runtime/src/connection/compatibility.ts:14` (`orchestrationProtocolCompatibilityError`), `packages/contracts/src/environment.ts:13` (`ORCHESTRATION_PROTOCOL_VERSION = 2`), `apps/web/src/env.ts:1-2` and `apps/web/src/environments/primary/target.ts:83-86` (desktop detection and primary target), `apps/desktop/src/backend/DesktopHomeOwner.ts` (home-ownership probe), `apps/desktop/src/app/DesktopEnvironment.ts:202-205` (Electron state files), `apps/desktop/src/app/chromiumLocalStorage.ts` and `legacyLocalStorageMerge.ts` (draft import pattern), `packages/ssh/src/tunnel.ts` (remote launcher: install lock, staging, probes; calls `serve` and `auth pairing create`, which Ferrum lacks), `apps/desktop/src/wsl/DesktopWslServerTree.ts`, `scripts/lib/fork/brand.ts` and `vite-rebrand.ts` (rebrand rules), `apps/server/src/persistence/Migrations.ts:253` (head 119), `fork/check.ts` and `.github/workflows/fork-guard.yml` (fork guard).
- Ferrum (`ttulttul/Ferrum` at `03f0d9e`): `src/main.rs:11-32` (bootstrap fields; fd≠0 is Unix-only), `src/main.rs:37-170` (CLI flags, data-dir precedence, exit codes 77/78), `src/config.rs:174` (default home `~/.t3`), `src/environment.rs:14,144` (`DATABASE_MIGRATION = 119`; `serverVersion` fixed at 0.1.13), `src/statev2.rs:60-112` (exact-ledger check, never migrates), `src/static_http.rs` (`--static-dir` SPA serving), `src/access_http.rs:53,86` (pairing over HTTP only; cookie origin allow-list `t3code://app`), `src/cors.rs` (wildcard CORS), `src/cloud_link.rs:15-151` (relay provisions only with relay/Clerk env), `src/preview_browser.rs` (headless Chromium pin and per-platform archives).
- Tauri 2.12.5 docs: sidecar `externalBin` (v2.tauri.app/develop/sidecar), capabilities `webviews` field (v2.tauri.app/security/capabilities), `Window::add_child` behind `unstable` (docs.rs tauri 2.12.5), deep-link plugin and single-instance `deep-link` feature (v2.tauri.app/plugin/deep-linking), updater signing and `latest.json` (v2.tauri.app/plugin/updater), NSIS same-version sidecar issue (tauri-apps/tauri#15134), `keyring` crate 3.6.x store features.
- This repo: the Tauri v2 + React 19 template (`src-tauri/src/lib.rs`, `src-tauri/src/bindings.rs`, `src-tauri/capabilities/`, `src-tauri/tauri.conf.json`, `.github/workflows/release.yml`, `docs/developer/`).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **Repo layout: pnpm workspace with the copied UI at `apps/web` and `packages/*`, and the shell at `src-tauri`.** The template's `src/` demo frontend, `quick-pane.html`, `locales/` and their Rust counterparts are removed. The copied code keeps its own toolchain (vite-plus `vp`, oxlint, its tsconfig base). The template's ESLint, ast-grep and knip gates apply only to the new `packages/tauri-bridge`. Rationale: the copied packages use NodeNext, `exactOptionalPropertyTypes` and their own lint rules, and the template's `src/**` rules would fire on code that should arrive unchanged. Instantiates the "v1 keeps the copied UI's internals" and pnpm Key Decisions.
- KTD2. **Brand constants live in `packages/shared/src/brand.ts`, mirrored in `src-tauri/src/brand.rs`.** The fields are `BRAND_NAME` ("Not3 Code"), `CLI_BIN_NAME` ("not3"), `URL_SCHEME` ("not3code"), `HOME_DIR_NAME` (".not3"), `APP_ID` (`io.github.hernandor.not3code`), `LINUX_DESKTOP_NAME` and `REPOSITORY_URL`, seeded from the fork's `FORK_BRAND`. Copied code that hard-codes "T3 Code", `t3`, `t3code` or `.t3` imports these constants instead. `apps/web/src/branding.ts` falls back to `BRAND_NAME`. User-facing strings that contain the brand become ICU messages with a `{brand}` argument. A one-time catalog migration rewrites the brand literal to `{brand}` in each translation and re-keys it with gt-i18n's `hashMessage`. Then `gt generate` covers `<T>` and context-keyed entries. The migration script is deleted after the copy. Upstream names that refer to the T3 project itself, such as `T3 Chat` and `@t3tools/*` package scopes, stay as they are. Instantiates the hard-fork Key Decision; governs R8, R10.
- KTD3. **The `DesktopBridge` is a TS shim over tauri-specta commands, installed by an initialization script.** `packages/tauri-bridge` implements the copied `DesktopBridge` type over `invoke`, `listen` and `Channel`. The main window's initialization script defines `window.desktopBridge` before app scripts run. It carries a snapshot of the eight synchronous getters (`getLocalEnvironmentBootstraps`, `getAppBranding`, `getSystemLocale`, `getPreferredSystemLanguages`, `getPrimaryPasteEnabled`, `getWindowFullscreenState`, plus `getLocalEnvironmentEnabled` and `getRelayTelemetryEnabled`), and events refresh the snapshot. The 75 UI call sites stay untouched. Rust commands live in `src-tauri/src/commands/<group>.rs`, mirroring the fork's `apps/desktop/src/ipc/methods/<group>.ts` names one to one, so parity is checked per group. Governs R4, R7.
- KTD4. **Ferrum is pinned by commit and built from source by this repo's CI.** `ferrum.pin.toml` at the repo root records the repo URL, commit (first pin `03f0d9e`), the upstream contract (0.1.13), the expected `DATABASE_MIGRATION` (119), and per-target sha256 values written by CI. Desktop targets build into `src-tauri/binaries/ferrum-<target-triple>[.exe]` for `externalBin`. Remote targets (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`) are static musl builds published as release assets. The build never sets `T3CODE_BUILD_*` relay variables. Governs R2, R3, R9.
- KTD5. **The app loads the UI from Tauri's own protocol and talks to Ferrum cross-origin with bearer tokens.** `frontendDist` is `apps/web/dist`. The CSP copies every directive of Electron's `makeDesktopContentSecurityPolicy`: `connect-src 'self' blob: http: https: ws: wss:`, `script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'` (the terminal and sql.js need WebAssembly), `img-src` and `media-src` with `http: https: blob: data:` (server-hosted assets), and its worker, frame, font and object sources. The Clerk and Cloudflare script sources are dropped. Remote and LAN origins are user-configured, so the schemes stay open, as Electron's did. Ferrum's cookie-session origin check accepts only `t3code://app`, so the shell mints a bearer token (`getLocalEnvironmentBearerToken`), and the UI's existing bearer path is used everywhere. Ferrum's CORS is a wildcard, so no server change is needed. Governs R2, R14.
- KTD6. **The sidecar is spawned with `std::process`, not `tauri-plugin-shell`, with the bootstrap JSON on stdin on every platform.** The path is resolved the way Tauri resolves `externalBin`, next to the app executable. Arguments are `--bootstrap-fd 0 --base-dir ~/.not3 --mode desktop --no-browser`. Ferrum reads the bootstrap with `serde_json::from_reader`, which returns only at EOF, so the shell writes the JSON and closes stdin at once, before readiness polling. The environment is cleared of `T3CODE_RELAY_URL` and `T3CODE_CLERK_*`, and `--relay` is never passed. Orphan safety: on Windows a Job Object with kill-on-close, on Linux `PR_SET_PDEATHSIG` in `pre_exec`, and on macOS orphan reaping at the next launch (KTD8). Rationale: plugin-shell offers no `pre_exec` or Job Object hook, and fd≠0 bootstrap is Unix-only in Ferrum. Governs R2, R9, R14.
- KTD7. **Readiness, ports and restarts.** Readiness means polling `GET /.well-known/t3/environment` until it returns 200; Ferrum has no desktop-readiness route. The preferred port is 3773, stored in shell settings. When the server is not exposed and 3773 is taken, the shell scans upward like the fork's `resolveDesktopBackendPort`. When it is exposed, the port is fixed and a conflict is an error. An unexpected exit triggers up to three restarts, waiting 1 s, 4 s and 16 s before each. If the third restart also fails, the UI shows a blocking error screen naming the log path. This keeps parity with Electron's backend recovery. Exit 78 (home owned) and 77 (managed policy) never restart. Governs R2, R19.
- KTD8. **Home pre-flight in Rust runs before every spawn.** Order: (1) ownership probe, reading `userdata/server-owner.sqlite` read-only and `server-runtime.json`, with the fork's grace wait for a quitting owner; (2) if the owner pid matches our recorded sidecar pid and launcher id in `userdata/tauri-sidecar.json`, kill it as our orphan, otherwise refuse per R19; (3) read the `statev2.sqlite` migration ledger and compare its full (id, name) list with the pinned Ferrum's reference ledger, refusing per R18 on any difference (older, newer or divergent names, which Ferrum also refuses) or on a V1-only `state.sqlite` home; (4) if no `userdata/tauri-backup-<migration>.done` marker exists, write `userdata/backups/statev2-<YYYYMMDD-HHMMSS>.sqlite` with `VACUUM INTO`, then the marker. One backup is taken per migration level, so a Ferrum bump takes a fresh one. A failed backup aborts the launch. The R18 message maps the migration level to an Electron release through a table in `src-tauri/src/home/release_map.rs`. Governs R15, R18, R19.
- KTD9. **Shell-owned files use a `tauri-` prefix in `~/.not3/userdata`.** These are `tauri-client-settings.json`, `tauri-connection-catalog.json`, `tauri-sidecar.json`, `tauri-import-v1.done` and the backup markers. Writes are atomic (temp file then rename). Electron's file names are never opened for write. Governs R17.
- KTD10. **Credentials use the `keyring` crate (3.6.x) with the `apple-native`, `windows-native` and `sync-secret-service` stores, called off the main thread.** The service name is `io.github.hernandor.not3code.tauri`, so entries never collide with Electron's. A store error (`PlatformFailure`, `NoStorageAccess`) puts the credential in session memory only and raises a one-time banner. Stronghold is rejected because it needs a user password. Governs R17.
- KTD11. **The remote launcher is new Rust code plus a POSIX shell script; the fork's `packages/ssh` is reference only.** Over the system `ssh` binary with ControlMaster, it: probes `uname -sm` and refuses anything but Linux x86_64/aarch64; pushes the musl binary (KTD4), downloaded once into the app cache and checked against `ferrum.pin.toml`; installs to `~/.not3/ferrum/versions/<commit>/` under a `mkdir` lock with staging and an atomic rename; reuses a running pinned server; otherwise starts a detached Ferrum (`setsid nohup`) with `--bootstrap-fd 0 --base-dir ~/.not3`, feeding it the bootstrap JSON from a pipe that closes after the JSON; then opens an `ssh -L` forward and exchanges the bootstrap token for a bearer session. The launcher records its launcher id beside each server it starts. When it reuses its own running server but no valid bearer session is stored (session-only credentials, a second desktop, an expired session), it stops that server gracefully and relaunches it with a fresh bootstrap token, asking first if turns are running. A server another launcher started is never killed silently. A Not3 TS server left by Electron Not3 (its runner under `~/.not3/runtime/versions/`) is reported as a separate status, and the UI offers to stop it and install the pinned Ferrum, with explicit confirmation. Ferrum accepts a bootstrap token only for 24 hours after start and has no CLI pairing command. So a Ferrum started by another launcher, with no bearer session stored for it, cannot be paired. The launcher reports that with the upstream pairing ask named, rather than offering adoption. Any other server, such as a TS server or a Ferrum with a stored session, is offered for adoption subject to R12. Before the first Ferrum launch on a remote home holding `userdata/statev2.sqlite`, the launcher copies it, with its `-wal` and `-shm` files, to `userdata/backups/statev2-<timestamp>.sqlite`. It writes a `tauri-backup-<migration>.done` marker and reports the backup path for the UI to show (R15). Versions that are not running are pruned. The app pushes the binary, so the remote host needs no internet access. Governs R3.
- KTD12. **The user-browsing preview is a child webview in the main window, behind Tauri's `unstable` feature.** The label is `preview-<id>`. No capability matches it: every capability file lists `webviews: ["main"]` and none uses a wildcard. `on_navigation` allows http/https only. `on_new_window` always denies the new window. An http/https URL opens as a new preview tab, as the fork's `previewWindowOpenAction` does, and every other scheme is dropped, so a preview page can never launch an OS handler. The element-pick message rides a `not3-preview://` asynchronous URI scheme handler that checks `webview_label()` and validates the payload. Geometry is synced from the UI's bounding rect. If Linux/Wayland child webviews prove unusable, U18 falls back to a separate preview window with the same label rule. Governs R5, R6.
- KTD13. **Provider sign-in returns through the `not3code://` deep link.** `tauri-plugin-deep-link` registers the scheme. `tauri-plugin-single-instance` with its `deep-link` feature, registered first, forwards warm-start URLs, and `get_current()` covers cold start. URLs are validated before they reach `receiveProviderAuthCallback`. The return-origin check that Electron applied to its `t3code://app` origin compares against the Tauri origin (`tauri://localhost`, `http://tauri.localhost`). Governs R4, R10.
- KTD14. **Identity: `productName` "Not3 Code", `identifier` `io.github.hernandor.not3code`, matching Electron's appId.** On macOS the app replaces Electron's bundle in `/Applications`. Electron's updater cannot deliver a Tauri build, so users move by reinstalling. Windows NSIS uses `currentUser` install mode, matching electron-builder's per-user default. Every release bumps the version, because NSIS does not replace `externalBin` on a same-version reinstall (tauri#15134). Governs R1, R10, R21.
- KTD15. **The compatibility gate lives in the copied `client-runtime`, next to `orchestrationProtocolCompatibilityError`.** A typed table `SUPPORTED_SERVERS` holds `{serverVersion: "0.1.13", orchestrationProtocolVersion: 2}`. Every connect and reconnect fetches the descriptor (`/.well-known/t3/environment`) before the WebSocket upgrade and refuses on mismatch. Only that descriptor GET happens against a refused server. A TS server reporting any other version, including the fork's own 0.1.12, is refused. Instantiates the 0.1.13-only Key Decision; governs R12, R13.
- KTD16. **Electron import is one Rust unit, guarded by a marker, that seeds web storage through the bridge snapshot.** It reads `client-settings.json` and the non-secret fields of `saved-environments.json` and `connection-catalog.json` (for legacy plaintext entries only; `encryptedCatalog` is skipped), plus composer drafts and prompt stash from Electron's Chromium LevelDB at `<appData>/not3code/Local Storage/leveldb`. LevelDB is read with a lock-free reader ported from `chromiumLocalStorage.ts`. Drafts reach the webview's `localStorage` through the initialization script on the first launch, mirroring the fork's preload `mergeLegacyLocalStorage`. `tauri-import-v1.done` is written only after every part succeeds. Each part is idempotent. Governs R16.
- KTD17. **WSL runs WSL2 only, through `wsl.exe -d <distro> --exec`.** The Linux x64 musl binary is copied to `~/.not3/ferrum/versions/<commit>/` inside the distro via `\\wsl$`. Bootstrap goes on stdin. A WSL1 distro gets a named refusal. Governs R3.

### High-Level Technical Design

Component boundaries:

```mermaid
flowchart LR
  subgraph App[Tauri app]
    WV[Main webview: apps/web] -->|window.desktopBridge| TB[packages/tauri-bridge]
    TB -->|invoke / listen| CMD[src-tauri commands/*]
    CMD --> HOME[home/: pre-flight, backup]
    CMD --> SC[sidecar/: supervisor]
    CMD --> IMP[import/: Electron state]
    CMD --> CRED[credentials: keyring]
    CMD --> REM[remote/: ssh, wsl launcher]
    PV[Preview child webview] -->|not3-preview:// only| CMD
  end
  SC -->|spawn, stdin bootstrap| F[Ferrum sidecar]
  WV -->|HTTP + WS, bearer| F
  WV -->|HTTP + WS via ssh -L| RF[Remote Ferrum]
  REM -->|ssh push + launch| RF
  F --> D[(~/.not3)]
```

Launch sequence (F1):

```mermaid
sequenceDiagram
  participant U as App start
  participant H as home pre-flight
  participant I as import
  participant S as sidecar supervisor
  participant F as Ferrum
  participant W as webview
  U->>H: probe ownership
  alt owned by another server
    H-->>W: R19 screen
  else our orphan
    H->>H: kill orphan, wait for lock
  end
  H->>H: read ledger vs pin
  alt mismatch or V1-only
    H-->>W: R18 screen (both levels + Electron release)
  end
  H->>H: VACUUM INTO backup if none for this level
  H->>I: run import if no marker
  I-->>U: snapshot (settings, drafts)
  U->>S: spawn
  S->>F: stdin bootstrap JSON
  loop until 200 or timeout
    S->>F: GET /.well-known/t3/environment
  end
  S-->>W: create window with init script (bridge snapshot)
  W->>F: descriptor check (KTD15), then WS with bearer
```

Sidecar lifecycle:

```mermaid
stateDiagram-v2
  [*] --> Preflight
  Preflight --> Blocked: R18 / R19 / backup failed
  Preflight --> Starting
  Starting --> Ready: descriptor 200
  Starting --> Crashed: exit or timeout
  Ready --> Crashed: unexpected exit
  Crashed --> Starting: restarts < 3 (backoff)
  Crashed --> Failed: restarts = 3, or exit 77/78
  Ready --> Stopping: quit or update install
  Stopping --> [*]: graceful stop, kill after 5 s
  Blocked --> [*]
  Failed --> [*]
```

Remote launcher decisions (KTD11):

```mermaid
flowchart TB
  A[ssh connect] --> B{uname: Linux x86_64 or aarch64?}
  B -- no --> X[named refusal]
  B -- yes --> C{pinned server already running?}
  C -- yes --> R[forward + bootstrap exchange]
  C -- no --> D{other server owns ~/.not3?}
  D -- yes --> E[offer adopt, then R12 check]
  D -- no --> G{pinned binary installed?}
  G -- no --> H[push binary, lock, stage, rename]
  G -- yes --> L[launch with stdin bootstrap]
  H --> L --> R
```

### Output Structure

```text
pnpm-workspace.yaml              # catalog, overrides, patchedDependencies (from the fork)
ferrum.pin.toml                  # KTD4
apps/web/                        # copied UI
packages/<30 copied packages>/   # contracts, shared (incl. brand.ts), client-runtime, provider-*, source-control-*, ...
packages/tauri-bridge/           # KTD3 shim + generated bindings.ts
patches/                         # web-relevant patches only
scripts/copy-ui/                 # one-time copy + catalog migration (removed after U2)
scripts/build-ferrum.ts          # KTD4
scripts/m0/                      # M0 runner and core-flow checklist
src-tauri/src/
  brand.rs                       # KTD2 mirror
  commands/<group>.rs            # one per fork IPC group
  home/{ownership,ledger,backup,release_map}.rs
  sidecar/{mod,bootstrap,port,orphan}.rs
  import/{mod,leveldb}.rs
  remote/{ssh,install,wsl,artifacts}.rs + remote/launcher.sh
  credentials.rs
  preview/{mod,scheme}.rs
docs/developer/m0-gap-list.md
docs/developer/bridge-parity.md
```

### Assumptions

These bets were not confirmed in a synthesis round. Review them before ce-work.

- The fork's copied packages build and test under this repo's pnpm and vite-plus with only path and config changes. A failure here hits a stop condition.
- Ferrum builds as static musl for Linux x64/arm64 with no code changes. If it does not, U3 falls back to glibc builds with a stated glibc floor.
- Ferrum builds and runs on Windows (`x86_64-pc-windows-msvc`). It is untested upstream, and U8's Windows smoke run is the first proof.
- The Electron release that matches migration 119 can be identified from fork tags (`v0.1.0` is the latest tag) when U7 fills the release table.
- `gt generate` can re-key the `<T>` and context-keyed catalog entries without a paid translation service. If it cannot, those entries fall back to rewritten English. That is acceptable for R11 because the languages are still offered.

### Sequencing

M0 (U1–U5) → M1 (U6–U13) → M2 (U14–U18). U19 lands in the fork independently and should merge before any fork upstream sync. Inside M1, U7 and U8 come before U9 and U10, because the bridge snapshot needs the sidecar's bootstrap entry.

---

## Implementation Units

| U-ID | Title | Key files | Depends on |
|---|---|---|---|
| U1 | pnpm switch and workspace layout | `package.json`, `pnpm-workspace.yaml`, template `src/` removal | — |
| U2 | Copy the UI and client packages | `apps/web/`, `packages/*`, `scripts/copy-ui/` | U1 |
| U3 | Ferrum pin and builds | `ferrum.pin.toml`, `scripts/build-ferrum.ts`, `.github/workflows/release.yml` | U1 |
| U4 | M0 run and gap list | `scripts/m0/`, `docs/developer/m0-gap-list.md` | U2, U3 |
| U5 | Server compatibility gate | `packages/client-runtime/src/connection/` | U2 |
| U6 | Shell identity, config, plugins | `src-tauri/tauri.conf.json`, `src-tauri/src/lib.rs`, `capabilities/` | U1, U2 |
| U7 | Home pre-flight and backup | `src-tauri/src/home/` | U3, U6 |
| U8 | Sidecar supervisor | `src-tauri/src/sidecar/` | U3, U7 |
| U9 | Bridge runtime and unavailable stubs | `packages/tauri-bridge/`, `src-tauri/src/bindings.rs` | U6, U8 |
| U10 | Core bridge groups | `src-tauri/src/commands/{window,local_environment,web_links,file_drag,notification_badge,cli_command,app_activation}.rs` | U9 |
| U11 | Settings, catalog, credentials | `src-tauri/src/commands/{client_settings,connection_catalog}.rs`, `credentials.rs` | U9 |
| U12 | Electron import | `src-tauri/src/import/` | U7, U9 |
| U13 | Self-update and release pipeline | `src-tauri/src/commands/updates.rs`, `.github/workflows/release.yml` | U8, U10 |
| U14 | Server exposure | `src-tauri/src/commands/server_exposure.rs` | U8, U10 |
| U15 | SSH remote launcher | `src-tauri/src/remote/`, `commands/ssh_environment.rs` | U3, U5, U11 |
| U16 | WSL environment | `src-tauri/src/remote/wsl.rs`, `commands/wsl.rs` | U15 |
| U17 | Provider sign-in | `src-tauri/src/commands/provider_auth.rs` | U6, U9 |
| U18 | Preview browser | `src-tauri/src/preview/`, `commands/preview.rs` | U9, U10 |
| U19 | Fork migration ceiling guard | fork: `fork/check.ts` | — |

### PR A — this repo (U1–U18)

Waits on: nothing.

#### M0: copied UI against Ferrum, no shell

### U1. pnpm switch and workspace layout

**Goal:** The repo is a pnpm workspace that can hold the copied packages, and the template demo frontend is gone.

**Requirements:** R8 (Key Decisions: pnpm, "v1 keeps the copied UI's internals"); KTD1.

**Dependencies:** none.

**Files:** `package.json`, `pnpm-workspace.yaml`, `pnpm-lock.yaml` (replaces `package-lock.json`), `AGENTS.md`, `docs/developer/*.md` (npm references), `.github/workflows/release.yml`, `eslint.config.js`, `sgconfig.yml`, `knip.json`, `tsconfig.json`; remove `src/`, `index.html`, `quick-pane.html`, `locales/`, `src-tauri/capabilities/quick-pane.json`, `src-tauri/src/commands/{quick_pane,preferences,recovery}.rs`.

**Approach:**
1. Run the template's `/change-package-manager pnpm` skill.
2. Create `pnpm-workspace.yaml` with `apps/*` and `packages/*`. Copy the fork's catalog, overrides, `strictPeerDependencies`, `allowBuilds` and the web-relevant `patchedDependencies` (list in the research dossier). Drop the Electron and mobile patches.
3. Remove the template demo frontend and its Rust commands. Keep the single-instance, window-state, updater, log, dialog, opener, clipboard, os and notification plugins.
4. Point the template's ESLint, ast-grep and knip globs at `packages/tauri-bridge/**` only (KTD1).
5. Rewrite `check:all` to run the workspace typecheck, `vp lint`, the template gates for `packages/tauri-bridge`, `cargo fmt --check`, `cargo clippy -D warnings`, workspace tests and `cargo test`.
6. Update AGENTS.md rule 0 to say pnpm.

**Patterns to follow:** the fork's root `package.json` scripts and `pnpm-workspace.yaml`.

**Test scenarios:** Test expectation: none — scaffolding and config. U2 proves the workspace resolves.

**Verification:** `pnpm install` resolves. `cargo build` succeeds with the demo commands removed. No file outside `docs/` still says `npm run`.

### U2. Copy the UI and client packages

**Goal:** `apps/web` and its workspace package closure live in this repo. Brand identity comes from constants, the 10 catalogs are migrated, and no Electron or relay code paths remain.

**Requirements:** R8, R9, R10, R11 (the hard-fork Key Decision); KTD1, KTD2.

**Dependencies:** U1.

**Files:**
- `apps/web/**`
- `packages/{contracts,shared,provider-core,secret-provider-core,secret-provider-onepassword,secret-provider-definitions,client-runtime,issue-tracker-linear,provider-acp-registry,provider-acp,effect-acp,provider-cursor,provider-fx,provider-grok,provider-kiro,provider-muse,provider-opencode,provider-pi,source-control-core,source-control-definitions,source-control-azure-devops,source-control-bitbucket,source-control-cursor-origin,source-control-forgejo,source-control-gitcafe,source-control-github,source-control-gitlab,source-control-tanstack-source,provider-testing,source-control-testing}/**`
- `scripts/lib/{public-config,tagged-source-version,third-party-licenses}/**`
- `apps/web/deps/pierre-words-*.tgz`, `tsconfig.base.json`, `tsconfig.effect.json`, `patches/*`
- `packages/shared/src/brand.ts`, `packages/shared/src/brand.test.ts`
- `scripts/copy-ui/` (temporary copy and catalog-migration scripts; removed at the end of the unit)
- `docs/developer/copied-ui.md`

**Approach:**
1. Copy from the fork at HEAD, leaving out `fork/`, `scripts/lib/fork/`, `scripts/fork-*`, `apps/server/src/fork/` and the fork's sync and guard workflows. Record the source commit in `docs/developer/copied-ui.md`.
2. Add `brand.ts` (KTD2). Replace hard-coded brand literals in the copied sources with imports, and remove each `FORK(...)` hook comment, keeping the hook's behavior when it is still needed.
3. Run the catalog migration (KTD2), then `gt generate`.
4. Remove `vite-rebrand` and the `fork/` imports from `apps/web/vite.config.ts`. Delete the relay, Clerk and OTLP-default `define`s and the code paths that read them, instead of stripping them at build time the way `offline.ts` and `public-config.ts` did.
5. Cut what only Electron or the relay reaches: Clerk bridge use, relay and T3 Connect UI, `exposeClerkBridge` callers. Leave in place the `window.desktopBridge` call sites that U9 serves.
6. Keep the gt config's 10 locales.

**Execution note:** Copy first and run the copied test suites before any edit, so the baseline is known. Then do the brand refactor and the cuts as separate commits.

**Patterns to follow:** the fork's `scripts/lib/fork/brand.ts` (`FORK_BRAND` field values and the rename rules, which show which literals are brand and which are not); `fork/README.md` (the list of removals and `FORK(...)` hooks to resolve).

**Test scenarios:**
- A grep over `apps/web/src` and the copied `packages/*/src` finds no user-visible `T3 Code`, `~/.t3`, `".t3"` or `t3code://` literal outside `brand.ts`.
- `T3 Chat` and the `@t3tools/*` package scopes are unchanged.
- The brand name shown in the window title, about dialog and settings comes from `BRAND_NAME`. Changing the constant in a test build changes all three.
- Catalog migration: an `en.json` entry for "T3 Code settings" becomes "{brand} settings" under the new `hashMessage` key. The de and ja catalogs carry the same key, with their translations rewritten to `{brand}`. Rendering it in German yields the German text containing "Not3 Code".
- A grep over the copied tree finds no `T3CODE_RELAY`, Clerk publishable key use, `FORK(` comment, or telemetry upload endpoint reachable from `apps/web/src`.
- The copied `unit` vp test projects pass, with only brand-string assertions updated.

**Verification:** `vp build` for `apps/web` produces `apps/web/dist`. The copied unit tests pass. The language picker lists 10 languages. `scripts/copy-ui/` is gone, and nothing under `fork/` or `scripts/lib/fork/` exists in this repo.

### U3. Ferrum pin and builds

**Goal:** One command builds the pinned Ferrum for the host triple into `src-tauri/binaries/`, and CI builds every desktop triple plus the two Linux musl remote targets.

**Requirements:** R2, R3, R9; KTD4.

**Dependencies:** U1.

**Files:** `ferrum.pin.toml`, `scripts/build-ferrum.ts`, `scripts/build-ferrum.test.ts`, `src-tauri/tauri.conf.json` (`bundle.externalBin`), `.github/workflows/release.yml`, `.gitignore` (`src-tauri/binaries/`).

**Approach:**
1. `build-ferrum.ts` clones Ferrum at the pinned commit into a cache directory and runs `cargo build --release --locked --target <triple>`. It copies the result to `src-tauri/binaries/ferrum-<triple>[.exe]` and prints its sha256.
2. Before building, it strips `T3CODE_BUILD_*` from the environment.
3. It refuses to build when Ferrum's `DATABASE_MIGRATION` in `src/environment.rs` differs from `ferrum.pin.toml`. That catches a pin bump that forgot the migration field. It also extracts the (id, name) migration ledger from Ferrum's reference schema into `src-tauri/src/home/ledger_pin.rs` for KTD8.
4. The CI matrix covers `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. Musl outputs are uploaded as release assets, and their sha256 values are written into the pin file for the release.

**Test scenarios:**
- Given a pin file whose migration is 119 and a Ferrum checkout reporting 119, the guard passes.
- Given a checkout reporting 120, the build stops with a message naming both numbers.
- Given `T3CODE_BUILD_RELAY_URL` set in the parent environment, the child cargo process does not see it.

**Verification:** Locally, `scripts/build-ferrum.ts` produces a host binary that answers `--help`. The descriptor it serves reports 0.1.13 and migration 119.

### U4. M0 run and gap list

**Goal:** The copied UI runs in a browser against Ferrum serving the static build, the core flows are exercised, and the gaps are listed and attributed.

**Requirements:** R22; F3 (the M0-style re-run is reusable).

**Dependencies:** U2, U3.

**Files:** `scripts/m0/run-m0.ts`, `scripts/m0/core-flows.md`, `docs/developer/m0-gap-list.md`.

**Approach:**
1. `run-m0.ts` builds `apps/web` and generates a random owner secret. It prints the Ferrum command for the user to run, `T3CODE_BOOTSTRAP_CREDENTIAL=<secret> ferrum --static-dir apps/web/dist --base-dir <scratch home> --mode web`, and the secret to enter on the browser's pairing screen. Per AGENTS.md rule 8, the user starts it.
2. `core-flows.md` is a fixed checklist: pair or sign in, create a project, start a thread, run a turn on each available provider, use a terminal, review a diff, run a git action, change settings, switch language, reconnect after a server restart.
3. Each gap is a row in `m0-gap-list.md` with the flow, symptom, owner (UI or Ferrum), and decision (fix, accept, report upstream). The owner's decisions close the M0 gate (Open Questions).
4. File the upstream asks listed under Deferred to Follow-Up Work.

**Execution note:** This is a manual, user-run gate. The executor prepares the runner and checklist, asks the user to run them, and records the results.

**Test scenarios:** Test expectation: none — a manual gate whose output is the gap list.

**Verification:** Every checklist row has a result. Every gap has an owner and a decision.

### U5. Server compatibility gate

**Goal:** The client refuses any server outside the supported table before RPC traffic starts, and names both versions.

**Requirements:** R12, R13; KTD15; AE3.

**Dependencies:** U2.

**Files:** `packages/client-runtime/src/connection/supportedServers.ts`, `packages/client-runtime/src/connection/compatibility.ts`, the connection-establishing module that calls it, `packages/client-runtime/src/connection/compatibility.test.ts`, and the incompatible-server message strings in `apps/web/src/i18n/translations/*.json`.

**Approach:**
1. Extend `orchestrationProtocolCompatibilityError` to check `serverVersion` against `SUPPORTED_SERVERS` as well.
2. Call the check on every connect and reconnect, before the WebSocket upgrade.
3. Return a typed error carrying the server's version and the supported version. The existing incompatible-protocol UI renders it.

**Patterns to follow:** the existing protocol check in `compatibility.ts`.

**Test scenarios:**
- Covers AE3. Given a descriptor `{serverVersion: "0.1.14", orchestrationProtocolVersion: 2}`, connecting raises the incompatible error with "0.1.14" and "0.1.13", and no WebSocket is opened.
- Given `{serverVersion: "0.1.12", orchestrationProtocolVersion: 2}` (a fork TS server), the connection is refused.
- Given `{serverVersion: "0.1.13", orchestrationProtocolVersion: 2}`, the connection proceeds.
- Given `{serverVersion: "0.1.13", orchestrationProtocolVersion: 3}`, the connection is refused and names protocol versions.
- Given a server that passed and then restarted reporting 0.1.14, the reconnect is refused.

**Verification:** The tests pass, and the M0 run connects to Ferrum without error.

#### M1: core shell with the sidecar

### U6. Shell identity, config and plugins

**Goal:** The Tauri app builds as Not3 Code, loads the copied UI, and has the plugins and capabilities v1 needs.

**Requirements:** R1, R6 (capability scoping), R10; KTD5, KTD12 (label rule), KTD13, KTD14.

**Dependencies:** U1, U2.

**Files:** `src-tauri/tauri.conf.json`, `src-tauri/tauri.{macos,windows,linux}.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`, `src-tauri/src/brand.rs`, `src-tauri/capabilities/{default,desktop}.json`, `src-tauri/icons/*`, `src-tauri/src/capabilities_test.rs`.

**Approach:**
1. Set the identity per KTD14. Point `frontendDist` and `devUrl` at `apps/web`. Set `beforeDevCommand` and `beforeBuildCommand` to the web dev and build scripts.
2. Apply the CSP per KTD5.
3. Add the `unstable` tauri feature, `tauri-plugin-deep-link`, and the single-instance `deep-link` feature (registered first).
4. Capabilities use `webviews: ["main"]` and never `windows`. No wildcard entries.
5. Generate icons from the fork's `≠3` mark in `assets/`.

**Test scenarios:**
- A Rust test parses every file in `src-tauri/capabilities/` and asserts that none has a `windows` field or a `*` glob, and that none matches a label starting with `preview-`.
- A Rust test asserts that the CSP `connect-src` allows `http:`, `ws:`, `https:` and `wss:`, that `img-src` allows `http:`, and that `script-src` has `'wasm-unsafe-eval'` and names no Clerk or Cloudflare host.
- A Rust test parses `packages/shared/src/brand.ts` and asserts every constant mirrored in `brand.rs` has the same value. It also asserts that `tauri.conf.json`'s `productName`, `identifier` and deep-link scheme equal `BRAND_NAME`, `APP_ID` and `URL_SCHEME`.

**Verification:** `pnpm tauri build --debug` succeeds on Linux. The user runs `pnpm tauri dev` and sees the copied UI in a window titled Not3 Code.

### U7. Home pre-flight and backup

**Goal:** Before any spawn, the shell refuses an owned or mismatched home with a clear message, and backs up the database once per migration level.

**Requirements:** R14, R15, R18, R19; KTD8; AE1, AE2, AE6; F1.

**Dependencies:** U3, U6.

**Files:** `src-tauri/src/home/{mod,ownership,ledger,backup,release_map}.rs`, `src-tauri/src/home/tests.rs`, `src-tauri/Cargo.toml` (`rusqlite` with `bundled`).

**Approach:**
1. Implement the KTD8 steps as one `preflight(home) -> PreflightOutcome` with the variants `Ready`, `OwnedByOther{pid, version}`, `MigrationMismatch{found, pinned, electron_release}`, `V1Only`, `BackupFailed{error}`.
2. Read the ledger with a read-only connection and never write `statev2.sqlite`.
3. The UI renders each blocking outcome as a full-window screen with a localized message.

**Patterns to follow:** the fork's `DesktopHomeOwner.ts` (read-only probe, grace wait); Ferrum's `statev2.rs:60-78` (the ledger shape it expects).

**Test scenarios:**
- Covers AE1. Given a fixture `statev2.sqlite` with ledger head 118, preflight returns `MigrationMismatch{found:118, pinned:119}` with the mapped release, and the file's bytes are unchanged.
- Covers AE1. Given ledger head 120, preflight returns `MigrationMismatch` naming 120 and 119.
- Covers AE2. Given a `server-owner.sqlite` held by an exclusive transaction from another process and a `server-runtime.json` with a foreign pid, preflight returns `OwnedByOther`.
- Given a lock held by the pid recorded in `tauri-sidecar.json`, preflight kills that process and returns `Ready` once the lock is released.
- Covers AE6. Given a matching ledger and no backup marker, `userdata/backups/statev2-<timestamp>.sqlite` exists and opens with the same row counts before `Ready` is returned.
- Given a backup marker for 119, a second preflight takes no backup.
- Given a home with only `state.sqlite`, preflight returns `V1Only`.
- Given ledger ids 1–119 where one migration name differs from the pinned ledger, preflight returns `MigrationMismatch` and leaves the file unchanged.
- Given a read-only `backups/` directory, preflight returns `BackupFailed` and no `Ready`.
- Given an empty home with no database, preflight returns `Ready` with no backup.

**Verification:** The tests pass with real SQLite fixtures.

### U8. Sidecar supervisor

**Goal:** The shell starts the pinned Ferrum on `~/.not3`, knows when it is ready, restarts it within bounds, and stops it on quit with no orphan left behind.

**Requirements:** R2, R9, R14, R23; KTD6, KTD7.

**Dependencies:** U3, U7.

**Files:** `src-tauri/src/sidecar/{mod,bootstrap,port,orphan}.rs`, `src-tauri/src/sidecar/tests.rs`, `src-tauri/src/lib.rs` (setup and `RunEvent` wiring).

**Approach:**
1. Generate a random `desktopBootstrapToken` per launch. Write the bootstrap JSON with `host`, `port`, `t3Home`, `desktopBootstrapToken` and `shellEnvironmentPrepared: true` to stdin, after the shell prepares the login-shell PATH as the fork does.
2. Record the pid and launcher id in `tauri-sidecar.json` (KTD9).
3. Emit the state transitions from the HTD lifecycle as events to the `main` webview only (`emit_to`).
4. On `ExitRequested`, send a graceful signal (SIGTERM, or `CTRL_BREAK_EVENT` on Windows), then kill after 5 s.
5. Pipe Ferrum's stdout and stderr to the log plugin under a `ferrum` target.

**Test scenarios:**
- Given a stub that reads stdin to EOF before it serves, the supervisor reaches `Ready`, which proves stdin is closed after the bootstrap write.
- Given a stub sidecar script that echoes stdin to a file, the bootstrap JSON contains `t3Home` set to the home path and the token, and the process environment has no `T3CODE_RELAY_URL`.
- Given port 3773 occupied and exposure off, the chosen port is the next free port.
- Given port 3773 occupied and exposure on, start fails with a port-conflict error.
- Given a stub that always exits 1, the supervisor restarts it three times with delays of 1 s, 4 s and 16 s, then reports `Failed`.
- Given a stub that exits 1 once and then serves, the state returns to `Ready` after one restart.
- Given a stub that exits 78, there is no restart and the state is `Failed` with the owned-home reason.
- Given a stub that serves the descriptor after 2 s, the state becomes `Ready` after the first 200.
- On Linux, killing the parent test process with SIGKILL terminates the child (`PR_SET_PDEATHSIG`).

**Execution note:** Use a stub sidecar for the tests. Also run a smoke test against the real Ferrum binary on Linux, and ask the user for a Windows smoke run before M1 is called done.

**Verification:** The user runs `pnpm tauri dev`. The app starts Ferrum on `~/.not3`, the UI lists existing threads, and quitting leaves no `ferrum` process behind.

### U9. Bridge runtime and unavailable stubs

**Goal:** `window.desktopBridge` exists before app scripts run, typed against the copied contract, and features outside v1 report unavailable.

**Requirements:** R4, R6, R7; KTD3; AE4.

**Dependencies:** U6, U8.

**Files:** `packages/tauri-bridge/src/{index,bridge,snapshot,unavailable}.ts`, `packages/tauri-bridge/src/bindings.ts` (generated), `packages/tauri-bridge/src/*.test.ts`, `src-tauri/src/bindings.rs` (export path), `src-tauri/src/init_script.rs`, `docs/developer/bridge-parity.md`.

**Approach:**
1. Build `packages/tauri-bridge` into one IIFE string that `init_script.rs` embeds, along with the JSON snapshot.
2. Methods without a Rust implementation throw a typed "not implemented" error during development, tracked per group in `bridge-parity.md`.
3. `snapShot.*` and `appleSpeech.*` return the unavailable states the UI already handles: `getSnapShotState` reports unsupported, and `appleSpeech.supportedLocales` returns an empty list.
4. Replace the preload-only methods: `getClientPlatform` from the OS plugin, `getWindowZoomFactor` from the webview, menu and quit events from Tauri events. Replace `getPathForFile` with paths from Tauri's drag-drop event.

**Patterns to follow:** the fork's `apps/desktop/src/preload.ts` (method set and sync/async split); this repo's `docs/developer/tauri-commands.md` (specta command pattern).

**Test scenarios:**
- A type test: `packages/tauri-bridge`'s exported object satisfies the copied `DesktopBridge` type, and `pnpm typecheck` fails if a method is missing.
- Given a snapshot with one primary bootstrap entry, `getLocalEnvironmentBootstraps()` returns it synchronously.
- Given a `snapshot-updated` event, a later synchronous getter returns the new value.
- Covers AE4. `getSnapShotState()` resolves to the unsupported state, and rendering the screenshot settings panel in a jsdom test shows the control disabled and throws nothing.
- Given the init script evaluated in a page whose origin is not the app origin, `window.desktopBridge` stays undefined.

**Verification:** The tests pass, and `bridge-parity.md` lists every `DesktopBridge` method with its group and status.

### U10. Core bridge groups

**Goal:** The window, local-environment, web-links, file-drag, notification-badge, CLI-command and app-activation groups work as in Electron.

**Requirements:** R4, R10, R23; KTD3.

**Dependencies:** U9.

**Files:** `src-tauri/src/commands/{window,local_environment,web_links,file_drag,notification_badge,cli_command,app_activation}.rs`, `src-tauri/src/menu.rs`, tests beside each module.

**Approach:**
1. One Rust module per fork group, method for method.
2. Build the native menu in Rust. Menu actions are emitted as `menu-action` events with the fork's action ids.
3. `cliCommand` installs a `CLI_BIN_NAME` launcher script on PATH that opens the app through `not3code://`, replacing the Electron CLI shim.
4. `getLocalEnvironmentBearerToken` exchanges the bootstrap token with Ferrum's auth endpoint and caches the bearer token for the session.

**Patterns to follow:** the matching `apps/desktop/src/ipc/methods/<group>.ts` in the fork.

**Test scenarios:**
- `toLocalBackendPath` maps a Windows path for a WSL backend the way the fork's tests expect. Port the fork's cases.
- `openExternal` refuses non-http(s) and non-`mailto:` schemes.
- `setNotificationBadge(3)` then `onNotificationBadgeClear` clears the badge state.
- `getLocalEnvironmentBearerToken` returns the same token on a second call within the session, and a fresh token after a sidecar restart.
- `setLocalEnvironmentEnabled(false)` stops the sidecar, and the snapshot reports disabled.
- `cliCommand.install` writes the launcher into a temp PATH dir, and `getState` reports installed.

**Verification:** The tests pass. The user checks menus, external links, the badge and file drag-in on their OS.

### U11. Settings, connection catalog and credentials

**Goal:** Client settings and the connection catalog persist in shell-owned files, and credentials go only to the OS store.

**Requirements:** R4, R17; KTD9, KTD10; AE7.

**Dependencies:** U9.

**Files:** `src-tauri/src/commands/{client_settings,connection_catalog}.rs`, `src-tauri/src/credentials.rs`, tests beside each.

**Approach:**
1. The catalog file holds entries with no secret fields. Each secret lives in the keyring under `io.github.hernandor.not3code.tauri` keyed by the entry id.
2. `setClientSettings` applies the language to the window snapshot.
3. Keyring calls run in `spawn_blocking`.

**Test scenarios:**
- Round trip: `setClientSettings` then `getClientSettings` returns equal values, and the file is `tauri-client-settings.json`.
- An interrupted write (simulated by a failure between temp write and rename) leaves the previous file intact.
- Covers AE7. With a mock keyring returning `PlatformFailure`, saving an SSH credential keeps it in session memory, the catalog file contains no secret, and the banner flag is set once.
- No code path opens `client-settings.json`, `saved-environments.json` or `connection-catalog.json` for writing (a test over the module's file-name constants).

**Verification:** The tests pass. On the user's OS, a saved credential appears in the OS credential manager under the Tauri service name.

### U12. Electron import

**Goal:** On first run, Electron's client settings, non-secret saved environments, drafts and prompt stash appear in the Tauri app, exactly once.

**Requirements:** R16; KTD16; AE5; F1.

**Dependencies:** U7, U9.

**Files:** `src-tauri/src/import/{mod,leveldb}.rs`, `src-tauri/src/import/tests.rs`, `src-tauri/tests/fixtures/electron-home/` (fixture LevelDB and JSON).

**Approach:**
1. Run after pre-flight and before the window opens.
2. Map Electron settings to `tauri-client-settings.json`. Saved environments become catalog entries with no secrets.
3. Drafts (`t3code:composer-drafts:v1`) and the prompt stash (`t3code:prompt-stash:v2`) go into the init-script snapshot, using the fork's merge rules.

**Patterns to follow:** the fork's `chromiumLocalStorage.ts` and `legacyLocalStorageMerge.ts`.

**Test scenarios:**
- Given the fixture Electron home, settings, two saved environments (no tokens) and the drafts all appear in the outputs, and the marker is written.
- Covers AE5. Given the marker present and the Electron settings changed afterwards, the next run imports nothing.
- Given a LevelDB with a corrupt log file, the reader returns the entries from intact tables. The marker is not written, so the next launch retries.
- Given no Electron data, the marker is written and nothing is imported.
- `t3.backgroundActivity.clientId` is never imported.

**Verification:** The tests pass. The user, with a real Electron profile, sees their drafts on first launch.

### U13. Self-update and release pipeline

**Goal:** Releases are built and signed for three OSes, and the app updates itself with the sidecar stopped first.

**Requirements:** R21, R24; KTD4, KTD14.

**Dependencies:** U8, U10.

**Files:** `src-tauri/src/commands/updates.rs`, `src-tauri/tauri.conf.json` (`plugins.updater`), `.github/workflows/release.yml`, `docs/developer/releases.md`.

**Approach:**
1. The bridge `updates` group wraps the updater plugin. The endpoint is this repo's GitHub `releases/latest/download/latest.json`.
2. Before install: if turns are running, the UI confirms. Then the sidecar stops, the update installs, and the app relaunches.
3. The release workflow builds Ferrum per triple (U3), then runs `tauri-action` with the signing key from repository secrets. It uploads the musl remote assets.
4. `docs/developer/releases.md` records key generation and the version-bump rule (KTD14).

**Test scenarios:**
- Given an update available and the supervisor in `Ready`, `installUpdate` stops the sidecar before calling the plugin's install (mock updater).
- Given running turns reported by the UI, `installUpdate` without confirmation returns a needs-confirmation result.

**Verification:** A tagged dry-run release on CI produces signed artifacts for every platform and a valid `latest.json`.

#### M2: remote, exposure, sign-in, preview

### U14. Server exposure

**Goal:** The user can expose the local server on the LAN or through Tailscale Serve, as in Electron.

**Requirements:** R3, R4; KTD7 (fixed port when exposed).

**Dependencies:** U8, U10.

**Files:** `src-tauri/src/commands/server_exposure.rs`, tests beside it.

**Approach:**
1. Exposure modes map to Ferrum flags on restart: `--host 0.0.0.0`, `--tailscale-serve` and `--tailscale-serve-port`.
2. `getAdvertisedEndpoints` lists the LAN addresses and the Tailscale name.
3. Pairing for other devices uses Ferrum's `POST /api/auth/pairing-token` with the owner bearer token.

**Patterns to follow:** the fork's `serverExposure.ts`.

**Test scenarios:**
- Setting LAN mode restarts the sidecar with `--host 0.0.0.0` and pins the port.
- `getAdvertisedEndpoints` with two fake interfaces returns both non-loopback IPv4 addresses.
- Turning Tailscale on with no `tailscale` binary on PATH returns an unavailable state, not an error.

**Verification:** The tests pass. The user opens the exposed URL from another device and pairs.

### U15. SSH remote launcher

**Goal:** Picking an SSH host installs or reuses the pinned Ferrum there and connects through a forward, with password prompts surfaced in the UI.

**Requirements:** R3, R12, R17; KTD11, KTD15; F2.

**Dependencies:** U3, U5, U11.

**Files:** `src-tauri/src/remote/{mod,ssh,install,artifacts}.rs`, `src-tauri/src/remote/launcher.sh`, `src-tauri/src/commands/ssh_environment.rs`, `src-tauri/src/remote/tests.rs`, `src-tauri/tests/remote_launcher.sh.bats` (or a Rust test that runs `launcher.sh` against a temp HOME).

**Approach:**
1. `discoverSshHosts` and `resolveSshHost` parse `~/.ssh/config` through `ssh -G`.
2. Password and passphrase prompts use `SSH_ASKPASS` pointed at the app, which drives the `onSshPasswordPrompt` events.
3. `launcher.sh` handles probe, lock, stage, install, reuse, launch and prune, emitting one JSON status line per step. The Rust side drives it.
4. `artifacts.rs` downloads the musl asset for the probed arch once and checks the sha256 from `ferrum.pin.toml`.
5. The bearer session comes from the bootstrap exchange over the forward. It is stored per KTD10.

**Patterns to follow:** the fork's `packages/ssh/src/tunnel.ts` (lock, staging, stale-owner recovery, password prompt flow), as reference only.

**Test scenarios:**
- `launcher.sh` in a temp HOME with a fake binary: the first run installs to `versions/<commit>/` and launches. The second run reuses the running server.
- `launcher.sh` with `uname -m` faked to `armv7l` exits with the unsupported-platform status naming the arch.
- Two concurrent `launcher.sh` runs: one installs and the other waits on the lock, then reuses.
- A stale lock whose owner pid is dead is taken over.
- A home owned by a server the launcher did not start: the status reports adoptable with its port, and nothing is killed.
- A home owned by an Electron-installed TS runner under `runtime/versions/`: the status reports the Electron server separately, and nothing is stopped without the confirm flag.
- The launcher's own server is running and no session is stored: it is stopped and relaunched once with a new bootstrap token.
- A Ferrum started by another launcher, with no stored session: the status reports cannot-pair, and nothing is stopped.
- A first launch on a home holding `statev2.sqlite`: a backup and its marker exist before Ferrum starts, and the status names the backup path. A second launch takes no new backup.
- An old version directory that is not running is pruned, and the running one is kept.
- A downloaded artifact whose sha256 differs from the pin is rejected and deleted.
- `ssh -G` output parsing yields the host, user, port and identity file.
- An adopted server reporting 0.1.12 is refused by U5's check, and the refusal names both versions.

**Execution note:** Test `launcher.sh` against a temp HOME locally. Ask the user for one run against a real Linux x64 or arm64 host before M2 is called done.

**Verification:** The tests pass. The user connects to a real SSH host, sees remote threads, and reconnects after closing the app.

### U16. WSL environment

**Goal:** On Windows, the user can run the pinned Ferrum inside a WSL2 distro and connect to it.

**Requirements:** R3; KTD17.

**Dependencies:** U15.

**Files:** `src-tauri/src/remote/wsl.rs`, `src-tauri/src/commands/wsl.rs`, tests beside them.

**Approach:**
1. `getWslState` lists distros and versions from `wsl.exe -l -v`, decoding its UTF-16 output.
2. Install reuses `launcher.sh` through `wsl.exe -d <distro> --exec sh`, including its remote backup step.
3. WSL2 forwards localhost, so the port is reached directly.

**Patterns to follow:** the fork's `wsl.ts` and `DesktopWslServerTree.ts`.

**Test scenarios:**
- Parsing a UTF-16LE `wsl -l -v` fixture yields the distro names, states and versions.
- A version-1 distro yields the WSL1 refusal.
- No distros yields an empty state with the install hint.

**Verification:** The tests pass on any OS. The user runs a WSL2 distro on Windows and connects.

### U17. Provider sign-in

**Goal:** Provider OAuth flows return into the app through `not3code://` on warm and cold start.

**Requirements:** R4, R10; KTD13.

**Dependencies:** U6, U9.

**Files:** `src-tauri/src/commands/provider_auth.rs`, `src-tauri/src/deep_link.rs`, tests beside them; the return-origin check in the copied UI's provider-auth module.

**Approach:**
1. Route deep-link URLs by host: provider-auth callbacks go to `receiveProviderAuthCallback`, and web links go to `webLinks.onOpen`.
2. Reject URLs whose scheme is not `not3code`, whose host is unknown, or that are over 8 KB.

**Test scenarios:**
- A valid `not3code://provider-auth/callback?state=...` is delivered to the pending flow with a matching state.
- A callback with an unknown state is dropped and logged.
- A `not3code://` URL with an unknown host is rejected.
- At cold start, `get_current()` returns the callback, and it is delivered after the UI signals ready (`appActivation.setReady`).

**Verification:** The user signs in to one provider on macOS and one on Windows or Linux.

### U18. Preview browser

**Goal:** The user browses previews in an embedded system webview that cannot reach the bridge, while agent automation runs on Ferrum's headless Chromium.

**Requirements:** R5, R6; KTD12.

**Dependencies:** U9, U10.

**Files:** `src-tauri/src/preview/{mod,scheme}.rs`, `src-tauri/src/commands/preview.rs`, `src-tauri/src/preview/tests.rs`.

**Approach:**
0. First, trace how the copied UI chooses a preview surface. `isPreviewSupportedInRuntime` and the desktop-hosted preview hooks switch to desktop hosting whenever `desktopBridge.preview` exists. In the fork, the TS server drove that desktop webview through `DesktopBrowserChannel`, which Ferrum lacks. Adjust the UI so agent sessions always use Ferrum's headless stream and only user tabs use the child webview (R5).
1. `createTab` adds a child webview `preview-<id>` positioned from the UI's rect. Navigation, zoom, find, mute, devtools and clearing cookies or cache map to webview APIs.
2. Methods with no system-webview equivalent report unavailable through the R7 path. These include `importBrowserCookies`, `startRecording`, and `captureScreenshot` when it is user-initiated.
3. Agent automation (navigation, input, evaluation, screenshots, screencast) is not routed through the shell. The UI uses Ferrum's preview RPCs, which drive its headless Chromium.
4. The element-pick script is injected with `initialization_script` into preview webviews only. It posts to `not3-preview://pick`.

**Test scenarios:**
- From a preview webview, invoking any app command fails the ACL check (a test using Tauri's mock runtime with label `preview-1`).
- The `not3-preview` handler accepts a pick payload from `preview-1` and rejects the same request from label `main` and malformed JSON.
- `on_navigation` allows `http://localhost:5173` and blocks `file:///etc/passwd` and `not3code://x`.
- From `preview-1`, `window.open` to `smb://host/x`, `file:///etc/passwd` or `ms-msdt:foo` opens nothing and never calls the opener. `window.open('https://example.com')` opens a new preview tab.
- `createTab` then `closeTab` leaves no webview with that label.
- Geometry updates resize the webview to the given rect.
- With `desktopBridge.preview` present, an agent preview session renders Ferrum's headless stream and creates no child webview (jsdom test on the preview surface selector).

**Execution note:** If the user reports a broken child webview on Linux/Wayland during M2 checks, switch to the separate-window fallback in KTD12 and keep the label rule.

**Verification:** The tests pass. The user opens a dev-server preview, picks an element into the composer, and an agent turn drives the preview through Ferrum.

### PR B — fork repo `HernandoR/not3code` (U19)

Waits on: nothing. This group is a separate PR because it changes a different repository; it can merge before or after PR A.

### U19. Fork migration ceiling guard

**Goal:** Fork CI fails when a change moves the TS migration head past the level the Tauri client's pinned Ferrum supports.

**Requirements:** R20.

**Dependencies:** none. The ceiling value 119 is taken from `ferrum.pin.toml` (U3) and duplicated into the fork as a constant.

**Files (fork repo):** `fork/check.ts`, `fork/migration-ceiling.json`, `fork/README.md`.

**Approach:**
1. `fork/check.ts` reads the last id in `apps/server/src/persistence/Migrations.ts` and compares it to `fork/migration-ceiling.json`.
2. On failure the message names both numbers and says a Ferrum bump must come first.
3. The existing `fork-guard.yml` runs it, so no workflow change is needed.

**Test scenarios:**
- Head 119 with ceiling 119 passes.
- Head 120 with ceiling 119 fails and names both numbers.

**Verification:** `node fork/check.ts` passes on the fork's current HEAD.

---

## Verification Contract

- **After U1:** `pnpm install` and `pnpm run check:all` (the rewritten gate from U1) pass.
- **Rust:** `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test` in `src-tauri/` pass. Every Rust unit adds tests beside its module.
- **Copied UI:** the copied `unit` test projects pass through the workspace test script. The `browser` project, which needs Playwright Chromium, runs in CI and is optional locally.
- **Bridge:** the workspace typecheck proves `packages/tauri-bridge` satisfies `DesktopBridge` (U9).
- **Bindings:** `pnpm rust:bindings` regenerates `packages/tauri-bridge/src/bindings.ts` with no diff after each command change.
- **Manual, user-run (AGENTS.md rule 8):**
  - M0 checklist (U4).
  - M1: `pnpm tauri dev` with a real Electron `~/.not3` copy on Linux, plus a Windows sidecar smoke run (U8).
  - M2: an SSH host (U15), WSL2 (U16), provider sign-in (U17) and preview (U18) on each OS the user has.
- **Fork (U19):** `node fork/check.ts` in the fork repo.

## Definition of Done

- Every unit's Verification holds, and its tests pass under the Verification Contract.
- `pnpm run check:all` passes on the PR A branch, and `node fork/check.ts` passes on the PR B branch.
- `docs/developer/m0-gap-list.md` has a decision on every row, and the owner has closed the M0 gate.
- `docs/developer/bridge-parity.md` shows every v1 `DesktopBridge` method implemented, and every out-of-v1 method reporting unavailable.
- No `scripts/copy-ui/`, no `fork/` tooling, no `FORK(` hook comments, no `vite-rebrand` import, and no template demo code (`quick-pane`, the preferences demo, `locales/`) remains.
- The rebrand leaves no reachable relay, telemetry-upload or Clerk path in `apps/web/src`.
- Abandoned-attempt code, experimental stubs and "not implemented" bridge throws are gone from the diff.
- AGENTS.md and `docs/developer/` describe pnpm, the copied-UI layout, the Ferrum pin bump procedure (F3) and the release steps.
