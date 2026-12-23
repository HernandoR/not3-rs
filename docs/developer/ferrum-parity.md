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

## Limits traced through the client contract

| Request | Native behavior |
| --- | --- |
| `provider.chatgpt.reconnect-profile`, `import-profile` and `handoff.subscribe` | With [Ferrum #41](https://github.com/HernandoR/Ferrum/pull/41), CLI accounts reconnect through fresh browser authorization on the primary. The destination keeps the credentials. The reference app-managed token bundle is unsupported. Older servers can use device sign-in for the default account. See [bridge parity](./bridge-parity.md). |
| `orchestration.dispatchCommand` with `checkpoint.rollback` | Pi can fork at a captured prompt entry in the current session. An uncaptured boundary or a switch to an earlier session file still fails in `checkpoint_rollback.rs`. |
| `git.preparePullRequestThread` | Azure DevOps refuses local checkout of a fork. Worktree mode takes a separate path. The local restriction also exists in the copied Azure DevOps provider. |
| `issues.templates`, `issues.react`, `issues.comment` | Jira advertises no templates or reactions. Linear rejects internal comments to avoid publishing a private note. |
| `pullRequests.setLabels`, `pullRequests.setReaction` | The Bitbucket adapter refuses these operations. |
| `server.updateServer`, `server.updateServerWithProgress`, `server.commitDesktopUpdate` | The bundled server follows the desktop update. Confirmation distinguishes prereleases from stable releases. Batch updates and deferred restarts pass the confirmed version to the desktop installer so a newer download requires fresh confirmation. |
