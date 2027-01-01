# Desktop bridge parity

The copied UI calls `window.desktopBridge`, typed by `DesktopBridge` in
`packages/contracts/src/ipc.ts`. In Electron Not3 the preload script
(`apps/desktop/src/preload.ts` in the fork) defined it over IPC handlers grouped in
`apps/desktop/src/ipc/methods/<group>.ts`. Here `packages/tauri-bridge` defines it over
tauri-specta commands in `src-tauri/src/commands/<group>.rs`, one Rust module per fork group.

## How the bridge is installed

- The shell creates the `main` window itself (`create: false` in `tauri.conf.json`) so it can
  attach an initialization script. Detached thread windows receive the same bundle with a
  fixed thread location, a separate command allowlist, and an event-only subscription capability.
  Preview webviews never get the script.
- The script is the bundled IIFE (`pnpm run bridge:build` writes
  `packages/tauri-bridge/dist/bridge.iife.js`, which `src-tauri/src/init_script.rs` embeds)
  followed by `install({ snapshot, allowedOrigins })`.
- `install` returns without defining `window.desktopBridge` unless the page's origin is one of
  the app's own (`tauri://localhost`, `http(s)://tauri.localhost`, and the dev server in
  development).
- The synchronous getters read a snapshot (`BridgeSnapshot` in `src-tauri/src/snapshot.rs`).
  The shell emits `snapshot-updated` with the whole snapshot whenever a value changes, and a
  reloaded page asks for the current one with `get_bridge_snapshot`. A `revision` counter makes
  the webview drop an older snapshot that arrives late.
- Rust and TypeScript share event names: `BRIDGE_EVENTS` in `packages/tauri-bridge/src/bridge.ts`.

## Thread windows and the tray

Both Labs options default to off. Thread windows use a fixed local application page and the
pair of environment ID and thread ID. A second request for the same thread focuses its window.
The main UI pauses its copy of the editor and restores only that thread’s draft when the window
closes. Detached windows keep panel and terminal layout changes in session storage. They use the
server browser where available. The main window owns OS links, SSH prompts, migrations and
notifications.

The shell registers a thread window before loading it, restricts navigation to its own app origin
and removes the registration on destruction. The native invoke handler verifies registration and
a command allowlist. A thread window cannot open another window, change server exposure or
start the updater. The thread-window plugin capability grants event subscriptions and window
controls on the exact webview label generated for that window. The main bridge snapshot is sent
to registered application windows only. A successful settings write also signals thread windows
to read the updated settings from disk. No settings are included in this event.

Broadcast mode under Labs applies local visual masks before settings finish loading, then follows
the device preference in the main and detached windows. It hides pairing data, QR codes and
personal window titles and masks recognizable sensitive text in the DOM and open shadow roots.
It leaves the original text available for copying and sending. It cannot guarantee redaction
of images, canvas terminal output, native menus, external pages or unrecognized text.

Windows and Linux can keep the application running when the main window closes. A tray icon
must exist first. Linux also checks for a registered StatusNotifier host at close time because
AppIndicator creation alone can succeed on desktops without a visible tray. Explicit Quit exits
normally. macOS keeps using the Dock. The sidecar receives `T3CODE_DESKTOP_SHELL=tauri` so
Linux terminal commands honor this app’s browser preference in a shared home.

## Where the shell keeps what the bridge saves

- Client settings and the connection catalog live in `~/.not3/userdata`, in the shell's own
  `tauri-client-settings.json` and `tauri-connection-catalog.json`. Each is written through a
  temporary file and a rename. Electron's `client-settings.json`, `saved-environments.json` and
  `connection-catalog.json` are never written.
- The catalog file has no secrets. Each `credentials` entry and each `remoteDpopTokens` entry
  goes to the OS credential store (Keychain, Windows Credential Manager, the Secret Service)
  under the service `io.github.hernandor.not3code.tauri`, as account
  `credentials/<connectionId>` or `remoteDpopTokens/<environmentId>`.
- When the store fails, the entry stays in memory for the session only, and the snapshot's
  `credentialStoreUnavailable` turns true once. The UI then shows a dismissible notice
  (`apps/web/src/components/desktop/CredentialStoreNotice.tsx`).
- `setClientSettings` puts the saved `language` in the snapshot. `getSavedLanguage` hands it to
  the UI, which renders in it before its own settings load (`apps/web/src/i18n/runtime.ts`).
- Network access lives in `tauri-desktop-settings.json`: the exposure mode, the port an exposed
  server keeps, and selected private addresses. A change restarts the local
  server with `--host 127.0.0.1`. The bootstrap field `privateHosts` is empty in local mode.
  In network mode it contains only user-selected IPv4 addresses present at startup. The
  picker offers RFC 1918 addresses and verified Tailscale IPv4 addresses. Port probes use
  the same scope. Restart the sidecar after changing networks to refresh the list.
  Without a matching selection the server stays on loopback.
- Ferrum binds each address separately on the same port. LAN listeners accept RFC 1918
  peers and Tailscale listeners accept peers in the shared 100.64.0.0/10 range. The check
  uses the TCP peer before routing HTTP or WebSocket requests. A proxy or source NAT can
  hide the original peer. Do not publish the port through a public proxy, tunnel or Funnel.
- Users manage private HTTPS proxies themselves. Old Serve preferences are ignored.
  Direct tailnet IP selection still uses interface names and local Tailscale status.

The boot screen reads migration progress only while the supervisor is starting a
migration. The shell reads the committed ledger prefix in read-only mode and reports
the next pending step. The display clears when the ledger is current or startup ends.

## Electron import on the first launch

`src-tauri/src/import/` runs once, before the main window opens, unless
`~/.not3/userdata/tauri-import-v1.done` exists. It only reads Electron's files.

- Electron's `client-settings.json` becomes `tauri-client-settings.json`, if the shell has none.
- Electron's `saved-environments.json` becomes `tauri-connection-catalog.json` (SSH and bearer
  entries; relay entries are dropped), if the shell has none. The encrypted bearer tokens are
  not read: users sign in to those environments again. Electron's `connection-catalog.json`
  holds only an `encryptedCatalog` and is not read.
- Electron's web storage is read from its Chromium profile (`<config dir>/not3code/Local
  Storage/leveldb`, origin `not3code://app`) without LevelDB's lock, so Electron may be running.
  `t3.backgroundActivity.clientId` and `t3code:snap-shot-setup-resume:v1` are left out. The rest
  rides the initialization script as `legacyLocalStorage`; the bridge merges it into
  `localStorage` with the fork's rules (`packages/tauri-bridge/src/legacyLocalStorage.ts`) once
  per webview session, then calls `complete_legacy_import`.
- The marker is written when every part succeeded: at once when there is no web storage to
  merge, otherwise on `complete_legacy_import`. A failed part (an unreadable file, a corrupt
  LevelDB table or log, a value over the storage quota) leaves it unwritten, and the next launch
  runs every part again; each part is safe to repeat.

## SSH environments

`src-tauri/src/remote/` starts Ferrum on a Linux or macOS host and forwards its port to
`127.0.0.1`. The commands are in `src-tauri/src/commands/ssh_environment.rs`.

- The system `ssh` runs with `BatchMode=yes` first. When the host asks for a password, the
  shell emits `ssh-password-prompt` and waits up to 3 minutes for `resolve_ssh_password_prompt`;
  then `ssh` runs again with the app executable as `SSH_ASKPASS`. The secret is kept in memory
  for that session only. On Linux and macOS one ControlMaster per host carries every command and
  the port forward; on Windows each command signs in again.
- Each target has a host-key policy, `hostKeyPolicy` (`strict` when absent; not part of the
  connection key). Under `strict` a key that differs from `known_hosts` fails the connection.
  Under `ask`, the shell reads the file, host and new fingerprint from ssh's "REMOTE HOST
  IDENTIFICATION HAS CHANGED" report, emits `ssh-host-key-prompt` and waits up to 3 minutes for
  `resolve_ssh_host_key_prompt`. On trust it runs `ssh-keygen -f <file> -R <host>` as an argv
  (no shell) and signs in once more with `StrictHostKeyChecking=accept-new`. That retry records
  whatever key the host presents then; it is not pinned to the fingerprint the user saw.
- A target may also carry `databaseDir`, a folder on the remote host for the server's SQLite files
  (`~`, `~/…`, `$HOME/…` or an absolute path; absent keeps them in the data folder). It is not part
  of the connection key. The launcher passes it as `--database-dir`, and restarts a server that
  was started with another folder. The client saves a change by re-registering the environment,
  which reconnects it, so the server restarts with the new folder.
- `launcher.sh` goes to `sh -s` on stdin, so the bootstrap token never shows in a process list.
  It checks `uname -s` and `uname -m` before creating files. Linux x86_64 and aarch64 use musl.
  Darwin arm64 (also reported as aarch64) and x86_64 use native Apple silicon and Intel binaries.
  macOS needs Remote Login enabled and uses the system `shasum`, `nohup` and `ps -ww` for
  verification, detached startup and process identification during reconnects and updates.
  Under a lock in `~/.not3`, the launcher installs the pinned Ferrum in
  `~/.not3/ferrum/versions/<commit>/` (pushed by the app, checked by sha256), backs up
  `statev2.sqlite` once before the first start, prunes versions no process runs, and starts
  Ferrum detached on port 0. A platform marker beside the executable triggers replacement
  when a home moves between Intel and Apple silicon even with the same pin. It reads the real port from `userdata/server-runtime.json`.
- The binary comes from the app cache, filled from the release asset `ferrum-<target>` whose
  sha256 `ferrum.pin.toml` records. A development build uses `src-tauri/binaries/` instead.
- An already running server is reused when this app started it, and restarted with a new token
  when the UI needs a pairing credential and cannot reuse a recent one. A server Electron Not3 started is stopped only after
  the user agrees in a dialog. A server another computer started cannot issue a pairing token:
  the connection fails with a message that says so. Any other running server is adopted without
  a token; the UI then checks its version.
- Onboarding requests a provisional tunnel claim. The catalog write retains the session
  only on success. Cancellation, failed authentication and reloading the main page release
  provisional claims. The last release closes only a session that nobody retained.
- **Reconnect and update** is available only when the launcher identified the active SSH route as
  `managed`. The client keeps that route ID on the prepared connection or compatibility failure.
  It closes the cached forward and runs the launcher again without requesting a pairing token.
  On a new pin the launcher stops its own old process, verifies and installs the replacement
  in the same home, and reopens the tunnel. This preserves the environment ID and bearer
  session without calling Ferrum's standalone `server.updateServer`.
  When a batch targets another version, the user must update this desktop first. An older
  server that advertises a usable self-updater keeps its built-in update action. Otherwise
  external servers and unconfirmed owners get instructions for the hosting app or the
  [standalone server](npm-release.md), with the selected release in the `npx` command.
- `disconnect_ssh_environment` closes the session and the port forward. The server keeps
  running on the host.

## WSL environment

`src-tauri/src/remote/wsl.rs` runs the same `launcher.sh` inside a WSL2 distro on Windows, with
`wsl.exe -d <distro> --cd ~ --exec sh -s`. The commands are in `src-tauri/src/commands/wsl.rs`.

- The settings (on or off, and the distro; none follows WSL's default) are kept in
  `tauri-wsl-settings.json`. A change starts, replaces or stops the server before the command
  answers, so `preflightError` carries the outcome.
- `getWslState` lists the distros from `wsl.exe --list --verbose` (UTF-16LE, or UTF-8 when
  `WSL_UTF8=1` is honoured). WSL counts as available when `System32\wsl.exe` exists and its
  service is registered. With no distro, the state is empty and `preflightError` says to run
  `wsl --install`. A WSL 1 distro is refused by name before anything runs in it.
- The binary is copied through `\\wsl$\<distro>` into the distro's `~/.not3/ferrum/staging/`;
  the launcher checks its sha256 and installs it. The database backup step runs as over SSH.
- WSL2 forwards the distro's loopback ports, so the environment is listed in the bridge
  snapshot as `wsl:default` or `wsl:<distro>` with `http://127.0.0.1:<port>/` and a fresh
  bootstrap token. Each app run starts the server again, because only this run knows the token.
- WSL stops a distro soon after its last `wsl.exe` session ends, so a `wsl.exe` child waits on
  the server's pid while it is wanted. Turning the backend or the local environment off, or
  quitting, stops the server.
- `setWslOnly(true)` is refused: the WSL backend runs only alongside the Windows one.

## Provider sign-in and `not3code://` links

`src-tauri/src/commands/provider_auth.rs` receives ChatGPT's OAuth callback on this computer;
`src-tauri/src/deep_link.rs` routes the links the OS hands the app.

- `receiveProviderAuthCallback` accepts only a ChatGPT PKCE request (`auth.openai.com`, S256, a
  `http://127.0.0.1:<port>/auth/callback` redirect). It listens on that loopback port, opens the
  URL in the browser, and answers only the request with this sign-in's state and one code or
  one error; anything else gets a 400 and the sign-in keeps waiting. It ends after 5 minutes,
  or on `cancelProviderAuthCallback` with the same URL. The callback goes back to the UI, which
  hands it to the environment that holds the PKCE verifier and stores the tokens. The shell
  neither logs nor keeps it.
- Links are routed by host: `open` to the folder-open queue, `new`, `threads` and `pair` to the
  webview's link queue (both wait until the webview says it listens, so cold-start links from
  `get_current()` arrive after it loads), and `app/settings…` or `app/welcome…` to the main
  window. A link with another scheme or host, or over 8 KB, is dropped and logged by its reason
  only.
- There is no `auth` route. The fork's `auth/codex?request=…` handoff ran the ChatGPT sign-in
  for whatever page launched the link and sent the OAuth code to the link's return address, so
  any web page could aim a user's code at `app.t3.codes`. Not3 has no hosted web app, so the
  route, its 303 redirect and the UI's "use desktop for automatic return" link were removed.
- With a connected local primary, the client opts into the Codex CLI callback variant of
  `provider.chatgpt.reconnect-profile`. The destination starts Codex. The primary runs
  `provider.chatgpt.handoff.subscribe`, binds the matching loopback port (1455 or 1457),
  and publishes the browser URL. After the user authorizes, `provider.chatgpt.import-profile`
  returns the code and state to the originating session on the destination. Only its CLI exchanges
  the code. Neither side reads the other machine's CLI files. Saved entries are email hints for
  fresh authorization, scoped to a provider instance and Codex home. Removing a hint leaves the
  CLI login alone. Both servers must support this extension.
- The client requests `isolatedCodexHomes` in `subscribeServerConfig`. Adding a managed account
  requires a Codex provider advertising `setup.isolatedCodexHomes`. Older servers need an upgrade
  before they can add accounts. An explicit shadow home or home path overrides the isolated
  default. The dialog closes automatically only after its own sign-in flow succeeds and that
  instance reports ChatGPT authentication. The shared-state overlay and conversion
  of an application-managed credential bundle are outside this flow.
- When a remote Ferrum server explicitly declines ChatGPT profile export, the default ChatGPT
  sign-in starts on that server through `provider.auth.start`. The Codex setup card shows the
  device code and opens the verification URL without starting a desktop callback listener.
  Saved account transfers and other failures keep their original error.
- An `app/…` link opens the page on the webview's own origin (`tauri://localhost`, or
  `http://tauri.localhost` on Windows). The return check (`provider_auth_return_url`, mirrored
  by `providerAuthReturnUrl`) accepts only this app's origins: `not3code://app`,
  `tauri://localhost` and `http://tauri.localhost`.

## Preview browser

`src-tauri/src/preview/` hosts the user's own preview tabs as child webviews of the main
window; `src-tauri/src/commands/preview.rs` exposes them. Agent automation never comes here:
Ferrum opens and drives those tabs in its headless Chromium (`runtime: "server"`), and the UI
streams them. A tab the user opens for the primary environment loads in a desktop webview; a
tab for another machine's environment uses that environment's server browser, because the
shell has no preview tunnel to reach its localhost. For SSH environments, `forwardPort`
binds `127.0.0.1` on this machine and connects to `127.0.0.1` on the SSH host. When
OpenSSH supports `ControlMaster`, the app explicitly adds and cancels each listener on its
authenticated session. Otherwise the app owns a foreground `ssh -N -L` process for each forward.
Each forward belongs to the exact authenticated session generation that authorized it, so a
reconnect cancels an in-flight standalone setup and old cleanup cannot remove the replacement
session's listeners. A local port is published only after the owning process confirms that it
bound the listener (`-O forward` success, or OpenSSH's own `-v` diagnostic log written with
`-E` for a standalone child), never from a TCP connect that another local listener could
answer; a taken port falls back to an ephemeral loopback port. Stopping a multiplexed forward
closes the listener to new connections; existing connections may finish while the SSH session
remains open. Disconnecting closes the session and its listeners.

### What a preview page can reach

Preview pages are untrusted. The shell keeps them away from the app:

- **No bridge, no app script.** Only application windows get the bridge initialization script. A preview
  webview gets `src-tauri/src/preview/page.js` only, which talks to nothing but the pick channel.
- **No commands.** The invoke handler is wrapped by `preview::only_application_webviews`, which rejects
  every app command from a preview, even on an application origin. Tauri skips its ACL check for app
  commands from a local origin (`tauri://localhost`, a registered scheme, the dev server), so
  without the wrapper a preview page on such an origin could call any of them. Plugin commands
  stay behind capabilities scoped to the app and thread windows. Both are tested with the
  mock runtime.
- **http(s) only.** `on_navigation` allows `http` and `https` (except the app's own
  `*.localhost` protocol hosts) and `about:blank`/`about:srcdoc`; `navigate` refuses other
  URLs. `file:`, `smb:`, custom schemes and the like are blocked.
- **No windows.** `window.open` and `target=_blank` never make a window: a web URL becomes a new
  preview tab through `onOpenLink`, and anything else is dropped.
- **Pick and pointer channel.** The page posts messages to `not3-preview://localhost/pick`
  (`http://not3-preview.localhost/pick` on Windows). Pick replies answer only the active
  `preview-<n>` or `preview-<n>-pip` surface of a tab that has a pending `pickElement`; switching
  surfaces cancels the pending pick. They refuse unknown fields and oversized values, and build
  the annotation from the URL and title the shell loaded, not from the page. Passive `mousemove`
  and `click` pointer coordinates are page-reported display data: the shell validates finite
  coordinates, rate-limits them per active surface (clicks included) in Rust, and forwards only
  accepted events to the UI via `preview-pointer-event`.
- **Picture-in-picture.** Opening Picture-in-Picture hides the inline child webview and creates
  an always-on-top `preview-<n>-pip` window with the exact same restrictions (http(s) navigation
  only, no bridge script, no capabilities, `only_application_webviews` rejects all commands, and the same
  preview or ephemeral incognito store). Back/forward step one shell-side history shared by both
  surfaces by navigating the active one, and element picking follows the active surface.
- **Artifacts.** Saved preview recordings pass identifier, MIME and size checks. Reads, reveals
  and clipboard copies authorize the path against the artifacts directory, open it relative to a
  trusted directory handle, reject symlinks or reparse points at open, and apply the byte cap to
  the opened handle.
- **Separate data.** Preview cookies and storage live in their own store (a `preview-browser`
  folder under the app's local data directory; a `WKWebsiteDataStore` identifier on macOS),
  apart from the main UI's. The incognito profile uses an ephemeral store.

### Gaps against Electron

Rows marked partial parity above fall short in these ways. They are the closest safe behaviour
the system webview allows; whether to close the capture gaps through Ferrum is an open decision.

| Feature | Electron | Here |
| --- | --- | --- |
| Profiles and partitions | A session partition per environment and profile | One shared preview store, plus an ephemeral store for incognito |
| `clearCache` | Clears the HTTP cache | The system webview has no cache-only clear: clears all preview browsing data, cookies and storage included |
| `setColorScheme` | Sets `prefers-color-scheme` per page | Records the choice in the tab state; pages follow the system scheme |
| `openDevTools` | Always available | Debug builds only; release builds leave the inspector out |
| `hardReload` | Reloads bypassing the cache | A normal reload |
| `goBack` / `goForward` | Chromium's navigation history | A shell-side history of committed loads shared by the inline and PiP surfaces; `pushState` steps of a single-page app are not counted |
| Load failures | `navStatus` reports `LoadFailed` | Never reported; a failed load ends as loaded |
| `findInPage` | Chromium's find bar matches and highlights | `window.find` highlights; the count comes from the page text and can differ from what is visible |
| `setForwardedShortcuts` | App shortcuts work while a preview has focus | Not forwarded: shortcuts work once the UI has focus |
| `setBounds` | The `<webview>` element is part of the DOM | A native webview drawn over the UI: DOM popovers and menus above the panel are hidden under it, device-viewport scaling is clipped to the panel, and a click in the preview does not dismiss UI popovers |
| `pickElement` | Annotation overlay with comments, voice, regions, strokes and a screenshot | Picks one element; source location and stack are empty. A page CSP that blocks the pick request makes the pick never resolve until it is cancelled |
| Annotation theme, send state, voice | Drive the overlay | Accepted and ignored |
| Preview tunnel and port forwards | Reach any remote environment's localhost via preview SOCKS5 proxy and WebSocket tunnel | No in-app preview tunnel (`onTunnelAccessRequest` / `resolveTunnelAccess`); port forwarding (`forwardPort`, `stopPortForward`, `listPortForwards`, `sharesLoopback`, `onPortForwards`) uses loopback-only OpenSSH listeners and reports locality from host/WSL/SSH/catalog state (non-SSH remote environments have no tunnel forwarding) |
| Cookie import | Imports cookies from an installed browser | Lists no source; `importBrowserCookies` is refused |
| Screenshots and screencast capture | Captured from the webview | Capture (`captureScreenshot`, `recording.startScreencast`) reports `capture-unavailable`; the UI still shows capture controls. Artifact actions (`recording.save`, `readArtifact`, `revealArtifact`, `copyArtifactToClipboard`), `pictureInPicture`, and `onPointerEvent` are implemented |

Tauri's window-state plugin saves the main window as it closes; while a preview webview is
attached, `main` is no longer a single-webview window, so that last save is skipped and the
state saved before it is kept.

## Status values

- **Implemented: synchronous, from the bridge snapshot**: a getter Electron's preload answered
  with `sendSync`, or a listener for a snapshot field.
- **Implemented in the webview, no command**: a preload-only method with a webview answer.
- **Implemented: Rust command**: calls the command in `src-tauri/src/commands/<group>.rs`.
- **Implemented: event the shell emits**: a listener whose event the shell sends.
- **Subscribes; the shell does not emit this event yet**: the listener is wired and stays
  silent until its group lands. Listeners never throw, so a screen that subscribes on mount
  keeps working.
- **Reports unavailable (not in v1)**: returns the state the UI already renders as unavailable.
  Screenshot capture reports `mode: "unavailable"`; dictation lists no supported locale.
- **Refused: rejects with a message the UI shows**: the shell cannot do this, and the UI's
  error path for the action names the missing feature.
- **Not implemented**: the promise rejects with `BridgeMethodNotImplementedError` (its `group`
  and `method` name the row below). No method has this status now; the parity test keeps it
  tied to the code if one comes back.
- **partial parity** after a status: the method works, short of what Electron did. The
  [Preview browser](#preview-browser) gaps say how.

## Desktop capability audit against T3 Code v0.1.15

- `getPathForFile` has a concrete ambiguity. Electron uses
  [the file object](https://github.com/pingdotgg/t3code/blob/d6af543d8fe027daae8034d1edc6daa10ba3768b/apps/desktop/src/preload.ts#L123).
  In `packages/tauri-bridge/src/bridge.ts`, `DroppedPaths.pathFor` looks up the first
  matching basename from the last native drag event. With `/one/project` and
  `/two/project`, two files named `project` both resolve to `/one/project` in a helper
  test. `SidebarFolderDrop` and `ChatComposer` use these paths. Delivery of such a
  multi-folder drop through a native webview still needs platform verification.
- `restartAudioService` returns false. The Linux recovery branch in
  `apps/web/src/speech/requestMicrophone.ts` retries after a successful restart of
  [Electron's Chromium audio utility](https://github.com/pingdotgg/t3code/blob/d6af543d8fe027daae8034d1edc6daa10ba3768b/apps/desktop/src/electron/ElectronAudio.ts#L16-L29).
  That process is absent under WebKitGTK. No equivalent failure has been reproduced.
- `startFileDrag` checks for a local file on Windows or macOS in both
  [Electron](https://github.com/pingdotgg/t3code/blob/d6af543d8fe027daae8034d1edc6daa10ba3768b/apps/desktop/src/ipc/methods/fileDrag.ts#L13-L31)
  and `src-tauri/src/commands/file_drag.rs`. The UI applies the same platform gate
  in `apps/web/src/useNativeFileDrag.ts`.
- `getRelayTelemetryEnabled` stays false with hosted relay support excluded.
  `getUpdateState` reports the app architecture as the host architecture and
  `runningUnderArm64Translation` as false. No current Not3 UI reads that flag.
  WSL-only mode remains deferred. Preview, SnapShot and Apple Speech limitations
  are recorded separately and excluded from this audit's feature count.

## Summary

- Implemented: synchronous, from the bridge snapshot: 18
- Implemented in the webview, no command: 12
- Implemented: Rust command: 91
- Implemented: event the shell emits: 18
- Subscribes; the shell does not emit this event yet: 3
- Reports unavailable (not in v1): 19
- Refused: rejects with a message the UI shows: 1
- Not implemented: rejects with `BridgeMethodNotImplementedError`: 0

## Methods

`preload` marks methods the fork's preload answered without an IPC group. `shell` marks
methods this shell adds to the contract: the local server state behind the blocking screen.

| Method | Group | Status |
| --- | --- | --- |
| `getThreadWindow` | thread_window | Implemented: synchronous, from the window bootstrap |
| `getOpenThreadWindows` | thread_window | Implemented: synchronous, from the bridge snapshot |
| `onThreadWindowsChange` | thread_window | Implemented: event the shell emits through snapshot updates |
| `showThreadWindow` | thread_window | Implemented: Rust command opens a scoped thread window or returns it to the main UI |
| `getAppBranding` | window | Implemented: synchronous, from the bridge snapshot |
| `getRelayTelemetryEnabled` | window | Implemented: synchronous, from the bridge snapshot |
| `getSystemLocale` | window | Implemented: synchronous, from the bridge snapshot |
| `getPreferredSystemLanguages` | window | Implemented: synchronous, from the bridge snapshot |
| `getPrimaryPasteEnabled` | window | Implemented: synchronous, from the bridge snapshot |
| `getWindowFullscreenState` | window | Implemented: synchronous, from the bridge snapshot |
| `getLocalEnvironmentBootstraps` | window | Implemented: synchronous, from the bridge snapshot |
| `getDatabaseMigrationProgress` | window | Implemented: Rust command |
| `getLocalEnvironmentBearerToken` | window | Implemented: Rust command |
| `restartAudioService` | window | Implemented in the webview, no command |
| `revealWindow` | window | Implemented: Rust command |
| `pickFolder` | window | Implemented: Rust command |
| `toLocalBackendPath` | window | Implemented: Rust command |
| `pickProjectFavicon` | window | Implemented: Rust command |
| `pickThemeFiles` | window | Implemented: Rust command |
| `setTheme` | window | Implemented: Rust command |
| `showContextMenu` | window | Implemented: Rust command |
| `feedbackLog` | feedback | Implemented: Rust command returning the last 32 session events as UTC times, levels and fixed categories only |
| `openExternal` | window | Implemented: Rust command |
| `readMedia` | window | Implemented: Rust command |
| `openSystemSettings` | window | Implemented: Rust command |
| `checkSystemPermission` | window | Implemented: Rust command |
| `probeRemoteEditors` | window | Implemented: Rust command |
| `pasteAsText` | window | Implemented: Rust command |
| `writeClipboardPng` | window | Implemented: Rust command |
| `copyFile` | file_copy | Implemented: Rust command stages up to 32 MiB of authorized asset bytes in a private temporary directory and puts the file on the native clipboard. The next successful file copy or app exit clears it. The webview restricts downloads to the connected environment's signed asset route and disallows redirects. |
| `getLocalEnvironmentEnabled` | localEnvironment | Implemented: synchronous, from the bridge snapshot |
| `setLocalEnvironmentEnabled` | localEnvironment | Implemented: Rust command |
| `getHostEnvironmentId` | localEnvironment | Implemented: Rust command |
| `setNotificationBadge` | notificationBadge | Implemented: Rust command |
| `onNotificationBadgeClear` | notificationBadge | Implemented: event the shell emits |
| `startFileDrag` | fileDrag | Implemented: Rust command |
| `cliCommand.getState` | cliCommand | Implemented: Rust command |
| `cliCommand.install` | cliCommand | Implemented: Rust command |
| `cliCommand.uninstall` | cliCommand | Implemented: Rust command |
| `cliCommand.addToPath` | cliCommand | Implemented: Rust command |
| `webLinks.setReady` | webLinks | Implemented: Rust command |
| `webLinks.onOpen` | webLinks | Implemented: event the shell emits |
| `appActivation.setReady` | appActivation | Implemented: Rust command |
| `appActivation.complete` | appActivation | Implemented: Rust command |
| `appActivation.onRequest` | appActivation | Implemented: event the shell emits |
| `getClientSettings` | clientSettings | Implemented: Rust command |
| `onClientSettingsChange` | clientSettings | Implemented: local notification to detached windows |
| `setClientSettings` | clientSettings | Implemented: Rust command |
| `getConnectionCatalog` | connectionCatalog | Implemented: Rust command |
| `setConnectionCatalog` | connectionCatalog | Implemented: Rust command |
| `discoverSshHosts` | sshEnvironment | Implemented: Rust command |
| `resolveSshHost` | sshEnvironment | Implemented: Rust command |
| `ensureSshEnvironment` | sshEnvironment | Implemented: Rust command |
| `releaseSshTunnelClaim` | sshEnvironment | Implemented: Rust command |
| `disconnectSshEnvironment` | sshEnvironment | Implemented: Rust command |
| `fetchSshEnvironmentDescriptor` | sshEnvironment | Implemented: Rust command |
| `bootstrapSshBearerSession` | sshEnvironment | Implemented: Rust command |
| `fetchSshSessionState` | sshEnvironment | Implemented: Rust command |
| `resolveSshPasswordPrompt` | sshEnvironment | Implemented: Rust command |
| `onSshPasswordPrompt` | sshEnvironment | Implemented: event the shell emits |
| `onSshPasswordPromptSettled` | sshEnvironment | Implemented: event the shell emits |
| `resolveSshHostKeyPrompt` | sshEnvironment | Implemented: Rust command |
| `onSshHostKeyPrompt` | sshEnvironment | Implemented: event the shell emits |
| `onSshHostKeyPromptSettled` | sshEnvironment | Implemented: event the shell emits |
| `getServerExposureState` | serverExposure | Implemented: Rust command |
| `setServerExposureMode` | serverExposure | Implemented: Rust command |
| `getPrivateNetworkHosts` | serverExposure | Implemented: Rust command |
| `setPrivateNetworkHosts` | serverExposure | Implemented: Rust command |
| `getAdvertisedEndpoints` | serverExposure | Implemented: Rust command |
| `getWslState` | wsl | Implemented: Rust command |
| `setWslBackendEnabled` | wsl | Implemented: Rust command |
| `setWslDistro` | wsl | Implemented: Rust command |
| `setWslOnly` | wsl | Implemented: Rust command |
| `getUpdateState` | updates | Implemented: Rust command |
| `setUpdateChannel` | updates | Implemented: Rust command |
| `checkForUpdate` | updates | Implemented: Rust command |
| `downloadUpdate` | updates | Implemented: Rust command |
| `installUpdate` | updates | Implemented: Rust command |
| `onUpdateState` | updates | Implemented: event the shell emits |
| `receiveProviderAuthCallback` | providerAuth | Implemented: Rust command |
| `cancelProviderAuthCallback` | providerAuth | Implemented: Rust command |
| `preview.setForwardedShortcuts` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.createTab` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.closeTab` | preview | Implemented: Rust command |
| `preview.registerWebview` | preview | Implemented in the webview, no command |
| `preview.setBounds` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.navigate` | preview | Implemented: Rust command |
| `preview.goBack` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.goForward` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.refresh` | preview | Implemented: Rust command |
| `preview.stopLoading` | preview | Implemented: Rust command |
| `preview.zoomIn` | preview | Implemented: Rust command |
| `preview.zoomOut` | preview | Implemented: Rust command |
| `preview.resetZoom` | preview | Implemented: Rust command |
| `preview.setZoomFactor` | preview | Implemented: Rust command |
| `preview.hardReload` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.setColorScheme` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.setAudioMuted` | preview | Implemented: Rust command |
| `preview.findInPage` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.stopFindInPage` | preview | Implemented: Rust command |
| `preview.setShown` | preview | Implemented in the webview, no command |
| `preview.setCaptureDrawn` | preview | Implemented in the webview, no command |
| `preview.openDevTools` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.clearCookies` | preview | Implemented: Rust command |
| `preview.clearCache` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.getPreviewConfig` | preview | Implemented in the webview, no command |
| `preview.resolveTunnelAccess` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.forwardPort` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.stopPortForward` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.listPortForwards` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.sharesLoopback` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.listBrowserImportSources` | preview | Reports unavailable (not in v1); partial parity, see [Preview browser](#preview-browser) |
| `preview.importBrowserCookies` | preview | Refused: rejects with a message the UI shows; partial parity, see [Preview browser](#preview-browser) |
| `preview.setAnnotationTheme` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.setAnnotationSendEnabled` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.annotationVoice.update` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.pickElement` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.cancelPickElement` | preview | Implemented: Rust command |
| `preview.captureScreenshot` | preview | Reports unavailable (not in v1); partial parity, see [Preview browser](#preview-browser) |
| `preview.revealArtifact` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.copyArtifactToClipboard` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.readArtifact` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.pictureInPicture.open` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.pictureInPicture.close` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.recording.startScreencast` | preview | Reports unavailable (not in v1); partial parity, see [Preview browser](#preview-browser) |
| `preview.recording.stopScreencast` | preview | Implemented in the webview, no command; partial parity, see [Preview browser](#preview-browser) |
| `preview.recording.save` | preview | Implemented: Rust command; partial parity, see [Preview browser](#preview-browser) |
| `preview.onTunnelAccessRequest` | preview | Subscribes; the shell does not emit this event yet; partial parity, see [Preview browser](#preview-browser) |
| `preview.onPortForwards` | preview | Implemented: event the shell emits; partial parity, see [Preview browser](#preview-browser) |
| `preview.annotationVoice.onEvent` | preview | Subscribes; the shell does not emit this event yet; partial parity, see [Preview browser](#preview-browser) |
| `preview.recording.onInput` | preview | Subscribes; the shell does not emit this event yet; partial parity, see [Preview browser](#preview-browser) |
| `preview.onStateChange` | preview | Implemented: event the shell emits; partial parity, see [Preview browser](#preview-browser) |
| `preview.onPointerEvent` | preview | Implemented: event the shell emits; partial parity, see [Preview browser](#preview-browser) |
| `preview.onOpenLink` | preview | Implemented: event the shell emits |
| `preview.onFindResult` | preview | Implemented: event the shell emits |
| `requestSnapShotPermissions` | snapShot | Reports unavailable (not in v1) |
| `getSnapShotState` | snapShot | Reports unavailable (not in v1) |
| `setupSnapShot` | snapShot | Reports unavailable (not in v1) |
| `previewSnapShotConfig` | snapShot | Reports unavailable (not in v1) |
| `applySnapShotConfig` | snapShot | Reports unavailable (not in v1) |
| `checkSnapShotShortcut` | snapShot | Reports unavailable (not in v1) |
| `setSnapShotShortcutSuppressed` | snapShot | Reports unavailable (not in v1) |
| `listPendingSnapShots` | snapShot | Reports unavailable (not in v1) |
| `readSnapShot` | snapShot | Reports unavailable (not in v1) |
| `setSnapShotAnimationDestination` | snapShot | Reports unavailable (not in v1) |
| `dismissSnapShotAnimation` | snapShot | Reports unavailable (not in v1) |
| `acknowledgeSnapShot` | snapShot | Reports unavailable (not in v1) |
| `onSnapShotEvent` | snapShot | Reports unavailable (not in v1) |
| `appleSpeech.supportedLocales` | appleSpeech | Reports unavailable (not in v1) |
| `appleSpeech.prepare` | appleSpeech | Reports unavailable (not in v1) |
| `appleSpeech.transcribe` | appleSpeech | Reports unavailable (not in v1) |
| `getClientPlatform` | preload | Implemented: synchronous, from the bridge snapshot |
| `onWindowFullscreenStateChange` | preload | Implemented: synchronous, from the bridge snapshot |
| `getPathForFile` | preload | Implemented in the webview, no command |
| `getWindowZoomFactor` | preload | Implemented: synchronous, from the bridge snapshot |
| `onMenuAction` | preload | Implemented: event the shell emits |
| `onQuitShortcut` | preload | Implemented: event the shell emits; Cmd+Q on macOS, Ctrl+Q in the main webview elsewhere. `confirmQuit` selects direct, hold or double press. Menu clicks quit directly. |
| `onTrackpadScrollBegin` | preload | Implemented: event the shell emits; macOS AppKit scroll phase began |
| `onTrackpadScrollEnd` | preload | Implemented: event the shell emits; macOS scroll ended (including momentum) or cancelled |
| `getLocalServerState` | shell | Implemented: synchronous, from the bridge snapshot |
| `onLocalServerStateChange` | shell | Implemented: synchronous, from the bridge snapshot |
| `getSavedLanguage` | shell | Implemented: synchronous, from the bridge snapshot |
| `getCredentialStoreUnavailable` | shell | Implemented: synchronous, from the bridge snapshot |
| `onCredentialStoreUnavailableChange` | shell | Implemented: synchronous, from the bridge snapshot |
