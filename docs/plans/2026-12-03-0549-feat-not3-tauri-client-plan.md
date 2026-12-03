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
- **Means:** a Tauri v2 shell written in Rust, a one-time copy of Not3's React UI, and a pinned Ferrum binary as the local server.
- **Product authority:** this Product Contract, owned by the repository owner. The server is out of scope: Ferrum (`ttulttul/Ferrum`) is reused as-is.
- **Open blockers:** none before planning. The M0 gate (R22) decides whether Ferrum's remaining gaps are acceptable for v1.

---

## Product Contract

### Summary

A Tauri v2 desktop app for macOS, Windows and Linux replaces Electron Not3 Code in place on the same `~/.not3` data. It runs Not3's React UI, copied once and owned here from then on. It bundles a pinned Ferrum release as a local sidecar, installs that same Ferrum on SSH and WSL hosts, and still connects to other remote servers. Delivery proves the copied UI against Ferrum in a plain browser before building the shell around it.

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
- **The repo switches from npm to pnpm.** The copied manifests rely on pnpm's catalogs, workspace protocol and patched dependencies, which npm cannot resolve. The switch uses the template's `/change-package-manager pnpm`. (session-settled: user-approved — chosen over rewriting every copied manifest for npm: that adds churn to code that should arrive unchanged.)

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

- R8. The UI is a one-time copy of the not3code fork's web UI and the client packages it depends on, taken from the fork's HEAD and owned in this repo from then on. The fork applies its Not3 rebrand at build time (`scripts/lib/fork/vite-rebrand.ts`), so the copy bakes that rebrand into the copied sources and re-keys all 10 catalogs once, and no build plugin is carried forward.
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

### Dependencies / Assumptions

- Ferrum is alpha (created 2026-11-19; README: "Expect breaking changes, incomplete features, and data loss"). It is MIT-licensed, though GitHub reports the license as NOASSERTION. It has no tagged releases yet.
- v1 parity is bounded by Ferrum. Its README lists known gaps: Cursor cannot run turns; provider extras such as subagents, `/compact` and forks are missing; Claude workflow tasks don't run; desktop power reports aren't received. It also lists 101 expected-failing provider-turn checks.
- Ferrum's CI and installer cover Linux and macOS only, so Windows server defects may first appear at M1 or M2.
- The in-app webview is the system webview: WebKit on macOS and Linux, WebView2 on Windows. Ferrum ships a headless Chromium preview host (`src/preview_browser_host.rs`) that R5 relies on.
- Unverified: the Expo mobile app works against Ferrum without changes.

### Outstanding Questions

**Resolve Before Planning**

- None.

**Deferred to Planning**

- Which Ferrum commit the app pins first, who builds it per platform (desktop targets plus Linux x64/arm64 for remote installs), and how the shipped binaries are verified.
- Whether the Tauri app reuses Electron Not3's bundle id (`io.github.hernandor.not3code`), and how existing Electron installs move to the Tauri build: through the updater, or by reinstalling.
- How the preview browser's user-browsing webview is hosted under Tauri, within R6's isolation rule, given that multi-webview support is still behind an unstable flag.
- Which parts of the copied packages are Electron- or relay-specific and get cut during the copy.
- How the UI's new Tauri origin satisfies two origin checks: Electron's provider-auth return check and Ferrum's cookie-session origin check.
- Whether the bundled Ferrum's relay provisioning, which agent tools can reach, must be disabled to uphold R9.
- At the M0 gate: which Ferrum gaps block v1 and which ship as known limitations.

### Sources / Research

- not3code fork (`HernandoR/not3code` at `a7d29e975e`): `packages/contracts/src/ipc.ts:1112` (`DesktopBridge`), `apps/desktop/src/ipc/methods/` (18 IPC groups, about 107 methods), `packages/client-runtime/src/connection/compatibility.ts:14` (`orchestrationProtocolCompatibilityError`), `packages/contracts/src/environment.ts:13` (`ORCHESTRATION_PROTOCOL_VERSION = 2`), `apps/desktop/src/ssh/DesktopSshEnvironment.ts:95` (remote archive keyed to the app version), `apps/desktop/src/preview/CdpRelay.ts` (CDP-driven preview automation), `apps/desktop/src/electron/ElectronSafeStorage.ts` (encrypted saved connections), `scripts/lib/fork/vite-rebrand.ts` (build-time rebrand), `apps/web/gt.config.json` (locale list), `fork/README.md` (fork removals and the locales note).
- Ferrum (`ttulttul/Ferrum` at `03f0d9e`): `README.md:72` (`T3CODE_STATIC_DIR` serves a built web client), `README.md:106` (pinned upstream `2e830d77`, v0.1.13), `README.md:151-156` (known gaps; older databases need a TS-server upgrade), `src/rpc_protocol.rs` (Effect-RPC JSON frames over `/ws`), `src/auth_service.rs` (bootstrap credential, WebSocket ticket, pairing), `src/preview_browser_host.rs` (headless Chromium preview host), `contracts/*.json` (method lists generated from upstream, with untyped payloads).
- This repo: the Tauri v2 + React 19 template (`README.md`, `src-tauri/`, `docs/developer/`).
