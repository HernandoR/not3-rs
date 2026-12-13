# Ferrum state on local disk, and a bounded state database

## Why

On `hernando-dev-pod2`, 2026-12-13 at 10:27 local time, the app warned that requests had waited more than 15 s: `orchestration.dispatchCommand`, `server.getProviderRuntimeModeLimits` and `orchestration.getArchivedShellSnapshot`.

- `/root/.not3` is a symlink to `/fsx/hernando/dotfile_home_link_src/.not3`. The pod's startup links every entry of `dotfile_home_link_src` this way. As a result, Ferrum's SQLite files are on Lustre, and that filesystem is 99% full.
- Ferrum writes `statev2.sqlite` on a tokio worker, synchronously. It holds the store write lock and the shared-writer mutex during the write (`src/control_state.rs:584-665`, `writer.write` at line 651, no `spawn_blocking`). When one Lustre RPC stalls (a thread was seen in `ptlrpc_set_wait`), every read that needs the store also waits.
- At the time of the stall, an agent ran heavy `uv run python` jobs in a `/fsx` worktree, and three Claude sessions were streaming at once.

## What the state really weighs

The 12 GB figure is **bytes written** by the Ferrum process (`/proc/<pid>/io` `write_bytes`) in about 38 h. It is not the size of a file. The files on disk are:

| File | Size |
| --- | --- |
| `userdata/statev2.sqlite` + WAL | 230 MB + 5 MB |
| `userdata/backups/` (two copies the app took before migrations) | 192 MB |
| `userdata/events.jsonl.migrated` (old journal, already imported by Ferrum#14) | **1.6 GB** |
| `ferrum-private.sqlite` + WAL | 0.5 MB + 4 MB |

Inside `statev2.sqlite`:

- `orchestration_events` has 51,669 rows. It takes 145 MB (63% of the file), plus about 15 MB of indexes.
- `turn-item.updated` alone has 18,353 rows and 54 MB of payload.
- Event payload by day: Dec 9 37 MB, Dec 10 51 MB, Dec 11 8 MB, Dec 12 2 MB, Dec 13 2 MB (part of the day).

### Why it grows: data that should be cleaned up and is not

1. **The event log is never pruned.** The reference server prunes events older than one day. It keeps the newest event of each stream, every `thread.created`, and a few others (`docs/shared-store.md:93`, `ProjectionMaintenance.ts`). Ferrum has no port of this step. It only reads the reference's `event-log-pruned-through` marker. Projections are the source of truth (the reference "never rebuilds projections from events"), so old events are dead weight.
2. **Nothing vacuums.** `auto_vacuum=INCREMENTAL` is set only on a new database, and nothing runs `incremental_vacuum`. `server.reclaimDatabaseSpace` answers "Nothing to reclaim".
3. **Deleted threads keep their rows.** Only the thread row gets `deletedAt` (`src/statev2/write.rs:712`). `orchestration_command_receipts` is never deleted either.
4. **Leftover files.** `events.jsonl.migrated` (1.6 GB) and the migration backups are never removed.

### Why so many bytes are written

- An event payload is the **whole record**, not a delta. Each update is written twice: once in `orchestration_events.payload_json` and once in the projection row.
- Streamed text is flushed every 50 ms (`TEXT_FLUSH`, `src/turn.rs:714`). Each flush is one `BEGIN IMMEDIATE` transaction that holds the full text so far. The bytes written therefore grow quadratically with message length.
- Every intermediate snapshot is written. Coalescing drops only superseded *live* (websocket) events.
- Each `CommandOutputDelta` is its own commit, even though the projection does not change. `Writer::write` has no early return for an empty commit (inferred from the code, not measured).
- `ferrum-private.sqlite` runs `synchronous=FULL`, so each drain is fsync'd.

### Rotation or pruning?

Rotating log files does not fit. The database is an event log plus projections, and the projections are what is read. The fix follows the reference:

- **Prune** events older than 24 h, keeping the same events the reference keeps, then run `PRAGMA incremental_vacuum` in small steps. Do it on a schedule (with the hourly `storage_cleanup` sweep), in `spawn_blocking`, in short transactions.
- **Write less:** skip commits that change nothing; write only the last snapshot in a `Snapshots` batch to `orchestration_events`; consider a longer text flush interval for persistence than for the live stream.
- **One-time cleanup:** delete `events.jsonl.migrated` once the import is confirmed, and keep only the newest migration backup.
- **Rebuild existing homes:** `auto_vacuum` cannot be switched on in place. An existing home needs a one-time `VACUUM` after the first prune, with Ferrum stopped (the app's preflight is a good place).

Each of these is a Ferrum change. Per AGENTS.md, it is made in `HernandoR/Ferrum` first, the pin is moved, and the same fix is offered upstream.

## Where Ferrum puts its state today

- The app sends `NOT3_HOME="$HOME/.not3"` (`src-tauri/src/remote/mod.rs:150`). `launcher.sh` then starts `ferrum --base-dir "$NOT3_HOME"`.
- Ferrum picks its state dir in this order (`src/main.rs:152-163`):
  1. `--data-dir` / `T3CODE_DATA_DIR`
  2. `--base-dir` / `T3CODE_HOME` + `/userdata`
  3. the bootstrap's `t3Home` + `/userdata`
  4. `~/.t3/userdata`
- `caches/` and `worktrees/` go beside the state dir when it is named `userdata`, and inside it otherwise (`src/config.rs:102-111`).
- **No knob moves only the databases.** `statev2.sqlite` is rebuilt as `state_dir.join(...)` in at least 15 places: `server.rs`, `rpc.rs`, `auth_service.rs`, `thread_search.rs`, `workflows.rs`, `feedback.rs`, `peer_links.rs`, `storage_cleanup/checkpoints.rs`, and others.
- Outside Ferrum, the app's home preflight opens `<home>/userdata/statev2.sqlite` itself (`src-tauri/src/home/mod.rs:101`, `backup.rs`), and `launcher.sh` checks `$USERDATA` for the database and the `tauri-*.done` markers.

## Option 1: drop the symlink, keep the whole home local, back it up to /fsx

`~/.not3` becomes a real directory on local disk. A backup path (an app setting per host, or an env var such as `NOT3_BACKUP_DIR`) receives regular copies.

Pros:

- No change to how Ferrum lays out its paths.
- Every hot file gets fast I/O: databases, provider logs, attachments.

Cons:

- **Worktrees would also be local** (`~/.not3/worktrees`). When the pod is recreated, uncommitted agent work is lost. Today `release-preview` and `mldatakit` worktrees live there. The worktrees could stay on /fsx through a second symlink, but then this is option 2 with extra steps.
- `secrets/`, `settings.json`, `mcp-oauth/` and `environment-auth.json` would need restoring too. Without them, the host has to be paired again after every pod recreation.
- The symlink comes from the pod's dotfile linking, not from this app. That linking would need an exclusion for `.not3`, which affects every pod that uses those dotfiles.
- The backup must copy everything except worktrees and caches, and the launcher must restore all of it before Ferrum starts.

## Option 2: keep the symlink, put only the SQLite files on a local path (recommended)

`~/.not3` stays on /fsx, so worktrees, settings, secrets, attachments and logs are unchanged. The databases move to a local directory, for example `~/.cache/not3/db` or `/var/lib/not3/<host-id>`.

Changes:

1. **Ferrum (fork first):** add `--database-dir` / `T3CODE_DATABASE_DIR`. Put the database paths behind `ServerPaths` (`statev2()`, `private_store()`, `owner_lock()`) and replace the 15+ `state_dir.join("statev2.sqlite")` sites with them. The default stays `state_dir`, so upstream behaviour is unchanged.
   - Move `statev2.sqlite`, `ferrum-private.sqlite` and the migration backups.
   - **Decide** where `server-owner.sqlite` goes. Today it is the lock that stops two servers from sharing one home. If the home on /fsx is shared by several pods, the lock must stay on /fsx (it only `stat`s every 5 s, which is cheap). Otherwise it can move with the databases.
2. **Ferrum: periodic backup.** Every N minutes (default 15) and at clean shutdown, use the SQLite backup API from `spawn_blocking` to write `<home>/userdata/backups/live/<host-id>/statev2.sqlite` (and `ferrum-private.sqlite`). Write a temp file, then rename it. Set it with `--database-backup-dir` / `T3CODE_DATABASE_BACKUP_DIR` and `--database-backup-interval`. The copy is per host, so two pods never overwrite each other.
3. **`launcher.sh`:** take `NOT3_DATABASE_DIR` from the app.
   - If the local database is missing and a backup exists, restore the newest backup (integrity check first), then start Ferrum with `--database-dir`.
   - Point the migration checks and the `tauri-*.done` markers at the database dir.
4. **App (`src-tauri`):**
   - Per-host setting "Database location" with the values default (in home) or local path. A remote host's default path is under the remote `$HOME/.cache`.
   - Send it in `LaunchRequest`.
   - Point the home preflight's ledger read and `backup::ensure` / `before_migration` at the same database path.
5. **One-time move:** stop Ferrum. Copy `statev2.sqlite` with the backup API (not `cp`, because of the live WAL) and `ferrum-private.sqlite` to the local path. Start Ferrum with `--database-dir`. Keep the old files until the first backup has run.

What a pod recreation costs: up to N minutes of thread history, restored from the last backup. Settings, secrets and worktrees are not lost.

## Independent of the move

- Run `Writer::write` on a dedicated blocking thread, the same pattern as `private-store`. That way a slow disk delays only the commit, not every tokio worker. The store write lock is still held, though, so the move above is still needed.
- Prune and write less (see "Rotation or pruning?"). This shrinks both the database and the backup copy, which matters because option 2 copies the whole file to Lustre at every interval.

## Decisions (2026-12-13)

- **Option 2.** The databases go on local disk and everything else stays on /fsx.
- **Prune first.** The prune and write-reduction work in Ferrum comes before the move.
- **One /fsx home per host.** Other pods may run Ferrum on the same /fsx home. Today they would share:
  - `environment-id`, so the app would see two servers as one environment;
  - `settings.json`, `secrets/` and pairing;
  - `worktrees/`, where two servers' threads could collide;
  - the owner lock, which would stop the second server from starting at all.

  So the link becomes per host: `~/.not3 -> <stateRoot>/.not3-hosts/<host-key>/.not3`.
  - **The key must stay the same when a pod is recreated.** The hostname `hernando-dev-pod2-cdccb8986-hzrkr` has a ReplicaSet hash and a pod suffix that change. So the key is the hostname with the two trailing `-<hash>` parts removed (`hernando-dev-pod2`), or an explicit override for machines that are not pods.
  - **The work is in the dotfiles repo:** `home/.chezmoidata/envlinks.toml` (`.not3` entry) and `scripts/env_links.py`, whose `target` is a fixed path today and needs a `{host}` placeholder.
  - **One-time move on `hernando-dev-pod2`:** stop Ferrum, move today's `.not3` to `.not3-hosts/hernando-dev-pod2/.not3`, re-link, start Ferrum.
- **Consequences for option 2:**
  - Each home now has one server, so `server-owner.sqlite` can stay in the /fsx home. It is only `stat`ed every 5 s and never written.
  - Backups go to `<home>/userdata/backups/live/`. That folder is already per host, so no host-id subfolder is needed.

## Contract between the app and Ferrum (option 2)

### Ferrum (fork first, stacked on `fix/prune-event-store`)

- **`--database-dir <DIR>` / `T3CODE_DATABASE_DIR`.** An absolute path. Default: the state dir, which keeps today's behaviour.
  - It holds `statev2.sqlite` and `ferrum-private.sqlite`, each with its `-wal` and `-shm`. Ferrum creates the dir with mode 700.
  - `server-owner.sqlite`, settings, secrets, logs and Ferrum's own pre-migration backups stay in the state dir (`<state dir>/backups/`), which is on /fsx and so durable.
  - Every place that builds a database path goes through `ServerPaths`, including the prune pass from Ferrum#23.
- **Start-up, when `<database dir>/statev2.sqlite` is missing**, in this order:
  1. **Move.** If the database dir differs from the state dir and `<state dir>/statev2.sqlite` exists, copy it there with the SQLite backup API (to a temp name, fsync, rename). Copy `ferrum-private.sqlite` the same way. Then rename the old files to `*.moved-<UTC stamp>` so nothing reads the stale copy.
  2. **Restore.** Else, if the live backup dir holds a copy, restore it the same way after `PRAGMA integrity_check` passes on it.
  3. **New.** Else, create a new database as today.

  This also covers turning the feature off: with `--database-dir` unset, a missing `<state dir>/statev2.sqlite` is restored from the live backup.
- **Live backup:**
  - `--database-live-backup-dir <DIR>` / `T3CODE_DATABASE_LIVE_BACKUP_DIR`. Default: `<state dir>/backups/live` when the database dir differs from the state dir; otherwise none.
  - `--database-live-backup-interval <SECONDS>` / `T3CODE_DATABASE_LIVE_BACKUP_INTERVAL`. Default 900; 0 turns it off.
  - The copy uses the backup API in `spawn_blocking`, in paced steps, so the writer is never held for long. It writes to a temp name, fsyncs, renames, and then writes `live.json` (`writtenAt`, last event sequence, migration head).
  - It skips an interval with no new commit, and runs once more at clean shutdown, bounded in time.
- `server.getDatabaseStorage` reports the database dir and the last live backup.

### Launcher and app (not3-rs)

- **Per host:** `SshTarget.databaseDir` (optional). Like `hostKeyPolicy`, it is not part of the connection key. It is set in the add-environment dialog and in the row's actions menu. Empty means the database stays in the home.
- **The script gets `NOT3_DATABASE_DIR`,** shell text expanded on the host, for example `"$HOME/.local/state/not3"`; empty means unset. When it is set, the launcher:
  - creates the directory and passes `--database-dir`;
  - records the value in `ferrum/server/database-dir`;
  - stops and restarts a reused managed server whose recorded value differs (stop reason `database-dir`);
  - for the migration backup and checks, uses `$NOT3_DATABASE_DIR/statev2.sqlite` when that file exists, and `userdata/statev2.sqlite` otherwise;
  - waits the long migration time when a move or restore is due.
- The flag is sent only when the field is set. The app's pin must therefore move to a Ferrum that knows the flag before anyone sets the field.

## Order

1. Ferrum (fork first): skip empty commits; prune events like the reference; incremental vacuum; one-time cleanup of `events.jsonl.migrated`.
2. dotfiles: per-host `.not3` link, then move the pod2 home.
3. Ferrum: `--database-dir` and the periodic backup.
4. Launcher and app: database location setting, restore at start, preflight paths.
5. Move `hernando-dev-pod2`'s databases to local disk and watch the slow-request warning and `/proc/<pid>/io`.

## Open questions

- Backup interval: 15 min is the proposal. The trade-off is lost history against about 1 MB/s of Lustre writes while a copy runs.
