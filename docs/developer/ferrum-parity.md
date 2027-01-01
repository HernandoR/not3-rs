# Ferrum integration notes

[Issue #59](https://github.com/HernandoR/not3-rs/issues/59) compares several revisions. Check
`ferrum.pin.toml` for the bundled revision. To test a local Ferrum checkout, run
`FERRUM_SOURCE_DIR="$HOME/Codes/Ferrum" pnpm run ferrum:build`. Running `pnpm run ferrum:build`
without that override restores the pinned sidecar.

## Native server settings under test

These checks cover the native server changes in [Ferrum #40](https://github.com/HernandoR/Ferrum/pull/40).
Workers support is tracked separately.

- Enable prompt suggestions in Labs. After a completed Codex or Claude turn, the composer
  offers a suggestion only for that run. Codex uses `thread/sample` when available. Claude sends
  a suggestion after its result. The server maps both to the run ID in the client projection.
- Set a project's automatic settlement delay to off to override the global delay. Pinned
  threads, active work, open terminal sessions, pending requests and watched pull requests
  prevent automatic settlement. The native sweep checks stored PR snapshots once a minute.
  An open link blocks merge settlement. The keep-PR setting also blocks inactivity settlement
  for linked threads. A closed, unmerged PR can still trigger settlement with both merge and
  inactivity rules disabled. A manual reopening overrides a pending automatic decision.
- Enable agent credit removal and squash a GitHub PR with a generated footer and a human
  co-author. The merge body should retain the human trailer and code examples. The server
  uses the head revision that supplied the body. Rebase, stack and merge queue operations
  keep their host-generated messages.

## Scheduled conversations and large attachments

[Issue #105](https://github.com/HernandoR/not3-rs/issues/105) tracks the hand-ported v0.1.18 features.
The following checks apply to the native Ferrum server.

- Fixed times follow the server's local weekdays across daylight saving changes. A scheduled
  gate runs in the task's workspace. Exit zero continues, a nonzero exit skips that occurrence,
  and a launch error or a 60-second timeout records a failure. Manual runs and authenticated
  webhook deliveries bypass the gate. A paused or edited task cannot claim an old gate result.
- Delivery defaults to `queue`. In `auto` mode a continuation can steer a compatible running turn.
  A busy thread keeps one outstanding occurrence. A blocked dispatch leaves other tasks free to
  run. Editing a task preserves its original `createdFrom` reference, if present. Before steering
  the scheduler checks the task and active turn again. A provider setup failure wakes queued work.
- Restart recovery checks accepted message receipts within a SQLite write transaction. A thread
  creation alone is insufficient. An unsent due one-time or interval occurrence remains eligible.
  Fixed times must still be inside the grace period. A manual run before the next slot does not
  move it forward. Ferrum cannot distinguish a manual run exactly at a due slot from the scheduled
  run when neither has a receipt. A malformed schedule stays untouched and other tasks can run.
- Moving a thread between projects on the same server rebinds its schedules. After a cross-machine
  handoff, a rejected dispatch disables the old binding only if the thread has finished moving
  and the binding still matches. A provider failure or a task rebound in the meantime leaves it on.
- For Claude, the server can send one automatic `/compact` after a scheduled turn that continues
  its conversation. The most recent usage must show at least 200,000 tokens and a known, unexpired
  cache on the same model and provider session. Early compaction requires at least one future
  continuation and every such run must fall after expiry. A webhook with unknown timing,
  a fresh session or a pending operation prevents this early action. The `off` setting disables
  automatic compaction. The explicit `beforeCacheExpires` setting retains its normal two-minute lead.
- Local files can be as large as 2 GiB on loopback, LAN and Tailscale when the server offers that
  limit. SSH tunnels and relays stay at 50 MiB. A lower server limit always wins. Uploads stream a
  `File` to a signed URL and the server checks the actual HTTP peer again. The wire value of
  `sizeBytes` stays at 50 MiB for larger files and `fullSizeBytes` carries the actual size.
- A message rewind reauthorizes large files on the original server and restores their references.
  A different environment needs a new upload. Remote previews that need to build a new Blob and
  preview captures that cross IPC are limited to 50 MiB. Provider-native images have a separate
  10 MiB limit per image. Ordinary files reach the provider through a saved path.

## Upgrade regression checks

- A cancelled or expired provider sign-in must finish cleaning up the login process
  before it reports completion. Check the Codex, Claude and Antigravity fixtures.
  For a same-computer Claude login, print the code URL first and delay the browser
  helper by 250 ms. The localhost callback should still win. When the helper
  supplies no URL within one second, the printed code page remains available.
- An already installed CLI skips the download phase. The installer keeps the user's
  existing PATH entries and leaves an absent PATH unset. In-place updates require an
  enabled instance, an allowed provider, an unchanged command and the installation
  lock. Active turns release their driver before the update starts.
- Pairing and guest links require the permissions for the access they convey.
  Checking a secret source and submitting a provider sign-out prompt both require
  provider management. A queued edit that omits attachments uses the stored files
  in the authorization decision and the submitted edit. Retries of an accepted
  command use the recorded receipt.
- Two projects may read the same PR with different credentials. Cache reads in
  their own project and server. Check the original link and project again before
  accepting a background refresh. A summary badge cannot replace a complete stack.
- Verify that an external database, its WAL and shared memory files, and both
  default and custom live backups stay out of file transfers and asset downloads.
  Test an old grant after moving the database and a link whose target changed.
  The checks identify resolved paths. A separate hard link under a different name
  is outside that guarantee.
- Interrupt history pruning and resume in the same day. An automatic reclaim
  returns up to 1,024 pages per pass. A manual reclaim can return the rest and
  must stop promptly on shutdown. Even a command with no effect takes the
  commit lock before persisting its receipt.

## Command server discovery

Run `cargo test --locked --lib idle_command_rss -- --ignored --nocapture --test-threads=1`
in the pinned Ferrum checkout. The fixture starts eight idle MCP sessions against the
same Python command. Distinct client identities force eight discoveries. Matching
identities allow the gateway to reuse a tool list. Each trial stops its children and
checks that the processes exited.

On an Apple Silicon Mac the three runs with separate identities started eight children
and reported a median of 74,064 KiB in summed child RSS. With matching identities
the median was 10,752 KiB for one child. These figures include shared pages and exclude
Ferrum. They measure the fixture after initialization and `tools/list`. A real tool
call still opens a separate process for each session that needs one.

## Project folders and binary files

- Checkpoint restores lock each affected Git index and apply the file changes through
  private indexes before publishing the result. If a restore fails, Ferrum attempts
  to roll back all affected repositories. The guard refuses target paths that would
  overwrite ignored files. Removing a `.gitignore` may expose previously hidden files
  in Git status. The files remain on disk. A hard kill in the middle of a multi-repository
  publish can still require manual recovery.
- `projects.createFromThread` promotes a managed No project folder in place. Sibling threads
  sharing that folder and their schedules follow it. A busy sibling prevents promotion.
- Two linked Ferrum servers on loopback exercised file handoff, refusal of a hard link, retry and
  preservation of the source folder. The archive allows 10,000 entries and 50 MiB. It skips
  `node_modules`, `.env`, `.env.*` and ignored files. Links and nested Git repositories are refused.
- Copying selected files to another machine uses `encoding: "base64"` on `projects.readFile` and
  `projects.writeFile` when both environments advertise `base64FileTransfer`. Otherwise the
  client uses text and restores any UTF-8 BOM. Reads return up to 1 MiB of source bytes. The
  client refuses a truncated copy. An optional `ifRevisions` guard compares up to 8 MiB and accepts
  an identical retry. Local RPC and remote agent tests cover byte preservation and path confinement.

## Relay client

The 0.1.18 client targets cloudflared 2026.12.2. The minimum accepted version is 2026.10.3.
The six platform entries in `packages/shared/src/relayClient.ts` use five distinct
[release assets](https://github.com/cloudflare/cloudflared/releases/tag/2026.12.2).
Windows ARM64 uses the x64 executable. The version probe and tunnel child both override
`GODEBUG` with an empty string so a retired Go setting cannot stop a connection. The
server does not change its own environment. Verify the probe with a stale value in the
parent shell and the connector with the Linux fake in `scripts/relay_client_parity.py`.

## Device hosts

- `device.close` with shutdown requires a session for the thread, host and device. A missing claim
  returns `DeviceOperationError` without advancing the list revision. Shutdown retires matching
  sessions in one update. Local and SSH hosts refresh in the background, and a stale discovery
  result cannot undo a later boot.
- On v0.1.18, configure Simlock pools under **Devices**. The Labs switch appears only when all
  selected, connected servers still use it. A policy locking the old switch off locks the pool
  list to an empty array. Settings exclude unsupported, opted-out and managed hosts from writes.
- For #105, Ferrum's `scripts/device_tools_parity.py` matched all 96 tool results and request
  checks against v0.1.18. It exercises launchers, daemon cleanup, Simlock leases and streams
  with a fake Android SDK, SSH transport, device hub, Simlock gateway and Expo API on loopback.
  On macOS, set `TMPDIR=/private/tmp` so both servers see the same canonical path.
- The separate SSH check on macOS identified the fake tunnels by PID in place of Linux `/proc`.
  Host groups in simultaneous Expo responses may arrive in either order. These checks leave
  real device provisioning, paid sessions and external SSH networks unverified.

## Limits traced through the client contract

| Request | Native behavior |
| --- | --- |
| `provider.chatgpt.reconnect-profile`, `import-profile` and `handoff.subscribe` | With [Ferrum #41](https://github.com/HernandoR/Ferrum/pull/41), CLI accounts reconnect through fresh browser authorization on the primary. The destination keeps the credentials. The reference app-managed token bundle is unsupported. Older servers can use device sign-in for the default account. See [bridge parity](./bridge-parity.md). |
| `orchestration.dispatchCommand` with `checkpoint.rollback` | Pi can fork at a captured prompt entry in the current session. An uncaptured boundary or a switch to an earlier session file still fails in `checkpoint_rollback.rs`. |
| `git.preparePullRequestThread` | Azure DevOps refuses local checkout of a fork. Worktree mode takes a separate path. The local restriction also exists in the copied Azure DevOps provider. |
| `issues.templates`, `issues.react`, `issues.comment` | Jira advertises no templates or reactions. Linear rejects internal comments to avoid publishing a private note. |
| `pullRequests.setLabels`, `pullRequests.setReaction` | The Bitbucket adapter refuses these operations. |
| `server.updateServer`, `server.updateServerWithProgress`, `server.commitDesktopUpdate` | The bundled server follows the desktop update. Confirmation distinguishes prereleases from stable releases. Batch updates and deferred restarts pass the confirmed version to the desktop installer so a newer download requires fresh confirmation. |
