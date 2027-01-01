#!/bin/sh
# Installs, reuses or starts the pinned Ferrum on a Linux or macOS host, in the data folder NOT3_HOME.
# The app sends this script to `sh -s` with its inputs set above it:
#   NOT3_HOME             the data folder, such as "$HOME/.not3"
#   NOT3_COMMIT           the pinned Ferrum commit, which names its version directory
#   NOT3_LAUNCHER_ID      this app install's id, recorded beside each server it starts
#   NOT3_MIGRATION        the database migration the pinned Ferrum runs, which names the backup marker
#   NOT3_MIGRATE          1 when the pinned Ferrum migrates an older home to NOT3_MIGRATION
#   NOT3_BOOTSTRAP_TOKEN  the token a newly started server accepts for 24 hours
#   NOT3_NEEDS_PAIRING    1 when the app holds no session for this host
#   NOT3_STOP_ELECTRON    1 when the user agreed to stop Electron Not3's server
#   NOT3_SHA256           the required digest of the installed executable
#   NOT3_SFX_SHA256       when set, verify the self-extractor before running it
#   NOT3_RELEASE_URL      when set, try fetching the archive before asking for a push
#   NOT3_DATABASE_DIR     an absolute folder for Ferrum's SQLite files, such as a local disk when
#                         the data folder is on a network file system (may be empty: they stay in
#                         userdata)
# It prints one JSON object per line, one per step. The last line is the outcome:
#   unsupported, need-binary, electron-server, cannot-pair, adoptable or ready.
# A failure exits non-zero with the reason on stderr.
set -eu

# The launch request chooses the home, backup and migration policy. In particular,
# T3CODE_DATA_DIR overrides even an explicit --base-dir in Ferrum.
unset T3CODE_HOME T3CODE_DATA_DIR T3CODE_DATABASE_DIR T3CODE_DATABASE_BACKUP \
  T3CODE_MIGRATE_DATABASE T3CODE_DATABASE_LIVE_BACKUP_DIR T3CODE_DATABASE_LIVE_BACKUP_INTERVAL

FERRUM_DIR="$NOT3_HOME/ferrum"
VERSIONS_DIR="$FERRUM_DIR/versions"
STAGED="$FERRUM_DIR/staging/$NOT3_COMMIT.$NOT3_LAUNCHER_ID"
STATE_DIR="$FERRUM_DIR/server"
LOCK="$FERRUM_DIR/.launch.lock"
LOCK_BREAK="$FERRUM_DIR/.launch.lock.break"
LOG_FILE="$FERRUM_DIR/server.log"
USERDATA="$NOT3_HOME/userdata"
RUNTIME_FILE="$USERDATA/server-runtime.json"
DATABASE_DIR="${NOT3_DATABASE_DIR:-}"
# Ferrum's default for --database-live-backup-dir when --database-dir is set.
LIVE_BACKUP="$USERDATA/backups/live/statev2.sqlite"
BINARY="$VERSIONS_DIR/$NOT3_COMMIT/ferrum"
LOCK_WAIT_SECONDS="${NOT3_LOCK_WAIT_SECONDS:-300}"
READY_WAIT_TICKS="${NOT3_READY_WAIT_TICKS:-300}"
MIGRATE_WAIT_TICKS="${NOT3_MIGRATE_WAIT_TICKS:-18000}"
STOP_WAIT_TICKS=50

json_string() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}

fail() {
  printf '%s\n' "$1" >&2
  exit 1
}

nap() {
  sleep 0.2 2>/dev/null || sleep 1
}

# 1. Probe before touching the home. Keep the OS with the architecture throughout installation.
OS="$(uname -s | tr -cd 'A-Za-z0-9_.-')"
ARCH="$(uname -m | tr -cd 'A-Za-z0-9_.-')"
case "$OS/$ARCH" in
  Linux/x86_64 | Linux/aarch64 | Darwin/arm64 | Darwin/aarch64 | Darwin/x86_64) ;;
  *)
    printf '{"step":"unsupported","os":"%s","arch":"%s"}\n' "$OS" "$ARCH"
    exit 0
    ;;
esac
printf '{"step":"probe","os":"%s","arch":"%s"}\n' "$OS" "$ARCH"
case "$DATABASE_DIR" in
  "" | /*) ;;
  *) fail "The database folder must be an absolute path on the host, not $DATABASE_DIR." ;;
esac

# 2. Lock: one launch at a time per data folder. A lock whose owner died is taken over under a
# second lock, so two waiters that both judged it stale cannot remove each other's lock.
mkdir -p "$FERRUM_DIR" "$VERSIONS_DIR"
lock_owner() {
  cat "$LOCK/pid" 2>/dev/null || true
}
take_stale_lock() {
  mkdir "$LOCK_BREAK" 2>/dev/null || return 1
  if [ "$(lock_owner)" = "$1" ]; then
    rm -rf "$LOCK"
  fi
  rmdir "$LOCK_BREAK"
}
release_lock() {
  if [ "$(lock_owner)" = "$$" ]; then
    rm -rf "$LOCK"
  fi
}
WAITED=0
UNOWNED=0
until mkdir -m 700 "$LOCK" 2>/dev/null; do
  OWNER="$(lock_owner)"
  if [ -n "$OWNER" ]; then
    UNOWNED=0
    if ! kill -0 "$OWNER" 2>/dev/null && take_stale_lock "$OWNER"; then
      continue
    fi
  else
    # The owner creates the lock, then writes its pid; give it a moment before judging.
    UNOWNED=$((UNOWNED + 1))
    if [ "$UNOWNED" -ge 5 ] && take_stale_lock ""; then
      UNOWNED=0
      continue
    fi
  fi
  if [ "$WAITED" -ge "$LOCK_WAIT_SECONDS" ]; then
    if [ -d "$LOCK_BREAK" ]; then
      fail "A launch stopped while recovering $LOCK. If no launch is running, delete $LOCK_BREAK."
    fi
    fail "Another launch has held $LOCK for too long."
  fi
  sleep 1
  WAITED=$((WAITED + 1))
done
printf '%s\n' "$$" >"$LOCK/pid"
trap release_lock EXIT
trap 'exit 1' HUP INT TERM PIPE
printf '{"step":"lock","waited":%s}\n' "$WAITED"

# 3. Who owns the data folder: the server named by Ferrum's runtime record, if it still runs.
runtime_field() {
  tr -d '\n' 2>/dev/null <"$RUNTIME_FILE" | sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p"
}
running() {
  case "$1" in "" | 0* | *[!0-9]*) return 1 ;; esac
  kill -0 "$1" 2>/dev/null || return 1
  if [ "$OS" = Darwin ]; then
    case "$(ps -p "$1" -o state= 2>/dev/null)" in
      "" | Z*) return 1 ;;
      *) return 0 ;;
    esac
  fi
  [ "$(sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | cut -c1)" != "Z" ]
}
command_line() {
  if [ "$OS" = Darwin ]; then
    # Double -w keeps long paths and arguments intact even without a terminal.
    ps -ww -p "$1" -o command= 2>/dev/null || true
    return
  fi
  tr '\0' ' ' <"/proc/$1/cmdline" 2>/dev/null || true
}

# A previous launcher could have used an inherited database folder even
# when the saved connection had none. Never choose a path from the host
# environment or start an empty database over an existing environment.
previous_database() {
  if [ -f "$USERDATA/environment-id" ] && [ -f "$USERDATA/server-owner.sqlite" ] &&
    [ -n "$STARTED_BY" ] && [ -n "$STARTED_COMMIT" ] && [ -f "$STATE_DIR/database-dir" ]; then
    return 0
  fi
  case "$STARTED_DATABASE_DIR" in
    /*) [ ! -f "$STARTED_DATABASE_DIR/statev2.sqlite" ] || return 0 ;;
  esac
  if [ -L "$USERDATA/backups/live" ] && [ ! -d "$USERDATA/backups/live" ]; then
    return 0
  fi
  for FILE in "$USERDATA/statev2.sqlite.moved-"* "$USERDATA/ferrum-private.sqlite.moved-"* \
    "$USERDATA/statev2.sqlite" "$USERDATA/statev2.sqlite-wal" "$USERDATA/statev2.sqlite-shm" \
    "$USERDATA/statev2.sqlite-journal" "$USERDATA/ferrum-private.sqlite" \
    "$USERDATA/ferrum-private.sqlite-wal" "$USERDATA/ferrum-private.sqlite-shm" \
    "$USERDATA/ferrum-private.sqlite-journal" "$LIVE_BACKUP" "$USERDATA/backups/live/ferrum-private.sqlite" \
    "$USERDATA/backups/live/live.json"; do
    if [ -e "$FILE" ] || [ -L "$FILE" ]; then
      return 0
    fi
  done
  return 1
}
guard_database() {
  if [ -n "$DATABASE_DIR" ]; then
    if { [ -e "$DATABASE_DIR" ] || [ -L "$DATABASE_DIR" ]; } && [ ! -d "$DATABASE_DIR" ]; then
      fail "The configured database folder $DATABASE_DIR is not a directory. Set Database folder to the directory containing statev2.sqlite and reconnect."
    fi
    # Allow an explicit location, a move from userdata, or a live restore.
    if [ -f "$DATABASE_DIR/statev2.sqlite" ] || [ -f "$LIVE_BACKUP" ]; then
      return 0
    fi
  fi
  if [ ! -f "$USERDATA/statev2.sqlite" ] && previous_database; then
    fail "The previous statev2.sqlite is missing from ${DATABASE_DIR:-$USERDATA}. Set Database folder to the previous folder on this host and reconnect. To use the default folder, stop Ferrum, back up both folders and restore a consistent copy of statev2.sqlite and its matching ferrum-private.sqlite (if present) into $USERDATA."
  fi
}
stop_server() {
  guard_database
  printf '{"step":"stop","pid":%s,"reason":"%s"}\n' "$1" "$2"
  kill "$1" 2>/dev/null || true
  TICKS=0
  while running "$1"; do
    [ "$TICKS" -lt "$STOP_WAIT_TICKS" ] || fail "The server with pid $1 did not stop. It was left running."
    TICKS=$((TICKS + 1))
    nap
  done
}

OWNER_PID=""
OWNER_PORT=""
OWNER_VERSION=""
if [ -f "$RUNTIME_FILE" ]; then
  RUNTIME_PID="$(runtime_field pid)"
  if running "$RUNTIME_PID"; then
    OWNER_PID="$RUNTIME_PID"
    OWNER_PORT="$(runtime_field port)"
    OWNER_VERSION="$(runtime_field serverVersion)"
  fi
fi
if [ -n "$OWNER_PID" ]; then
  # A pid can outlive its server after an unclean death and be reused by an unrelated process.
  case "$(command_line "$OWNER_PID")" in
    *"$VERSIONS_DIR/"* | *"$NOT3_HOME/runtime/versions/"*) ;;
    *)
      OWNER_PID=""
      OWNER_PORT=""
      OWNER_VERSION=""
      rm -f "$STATE_DIR/pid"
      ;;
  esac
fi
# A home copied to another machine can contain a different build of this same commit.
# Releases before platform markers only installed Linux binaries.
PLATFORM="$OS/$ARCH"
if [ "$PLATFORM" = Darwin/arm64 ]; then
  PLATFORM=Darwin/aarch64
fi
INSTALLED_PLATFORM="$(cat "$VERSIONS_DIR/$NOT3_COMMIT/platform" 2>/dev/null || true)"
if [ -z "$INSTALLED_PLATFORM" ] && [ "$OS" = Linux ]; then
  INSTALLED_PLATFORM="$PLATFORM"
fi

STARTED_PID="$(cat "$STATE_DIR/pid" 2>/dev/null || true)"
STARTED_BY="$(cat "$STATE_DIR/launcher" 2>/dev/null || true)"
STARTED_COMMIT="$(cat "$STATE_DIR/commit" 2>/dev/null || true)"
STARTED_DATABASE_DIR="$(cat "$STATE_DIR/database-dir" 2>/dev/null || true)"

# A Ferrum that is migrating holds the home's lock but writes its runtime record only once it
# answers. One this launcher or another started, still running with no record yet, is a launch in
# progress: its pid file and log stay, and this run waits for it as long as a migration takes
# rather than starting a second Ferrum that fails on the lock.
if [ -z "$OWNER_PID" ] && running "$STARTED_PID"; then
  case "$(command_line "$STARTED_PID")" in
    *"$VERSIONS_DIR/"*)
      TICKS=0
      while [ "$(runtime_field pid)" != "$STARTED_PID" ] && running "$STARTED_PID"; do
        [ "$TICKS" -lt "$MIGRATE_WAIT_TICKS" ] ||
          fail "Ferrum with pid $STARTED_PID is still starting. It was left running. Its log is $LOG_FILE."
        TICKS=$((TICKS + 1))
        nap
      done
      if [ "$(runtime_field pid)" = "$STARTED_PID" ]; then
        OWNER_PID="$STARTED_PID"
        OWNER_PORT="$(runtime_field port)"
        OWNER_VERSION="$(runtime_field serverVersion)"
        if [ "${NOT3_MIGRATE:-0}" = "1" ] && [ "$STARTED_COMMIT" = "$NOT3_COMMIT" ]; then
          : >"$USERDATA/tauri-opened-$NOT3_MIGRATION.done"
        fi
      fi
      ;;
  esac
fi

prune_versions() {
  for VERSION_DIR in "$VERSIONS_DIR"/*; do
    [ -d "$VERSION_DIR" ] || continue
    [ "${VERSION_DIR##*/}" != "$NOT3_COMMIT" ] || continue
    if [ "$OS" = Darwin ]; then
      # If the process list is unavailable, leave old versions alone.
      PROCESSES="$(ps -axww -o command=)" || return 0
      case "$PROCESSES" in *"$VERSION_DIR/"*) continue ;; esac
    else
      IN_USE=0
      for PROCESS in /proc/[0-9]*; do
        case "$(command_line "${PROCESS##*/}")" in
          *"$VERSION_DIR/"*) IN_USE=1 && break ;;
        esac
      done
      [ "$IN_USE" -eq 1 ] && continue
    fi
    rm -rf "$VERSION_DIR"
    printf '{"step":"prune","removed":"%s"}\n' "$(json_string "${VERSION_DIR##*/}")"
  done
}

adoptable() {
  printf '{"step":"adoptable","port":%s,"pid":%s,"serverVersion":"%s"}\n' \
    "$OWNER_PORT" "$OWNER_PID" "$(json_string "$OWNER_VERSION")"
  exit 0
}

if [ -n "$OWNER_PID" ]; then
  if [ "$OWNER_PID" = "$STARTED_PID" ] && [ "$STARTED_BY" = "$NOT3_LAUNCHER_ID" ]; then
    if [ "${NOT3_NEEDS_PAIRING:-0}" = "1" ]; then
      # Ferrum issues no new pairing token while it runs; only a restart brings a fresh one.
      stop_server "$OWNER_PID" pairing
    elif [ "$STARTED_COMMIT" != "$NOT3_COMMIT" ] || [ "$INSTALLED_PLATFORM" != "$PLATFORM" ]; then
      stop_server "$OWNER_PID" version
    elif [ "$STARTED_DATABASE_DIR" != "$DATABASE_DIR" ]; then
      # Ferrum reads --database-dir once, at start; it moves the files there itself.
      stop_server "$OWNER_PID" database-dir
    else
      prune_versions
      printf '{"step":"ready","kind":"managed","port":%s,"pid":%s,"reused":true}\n' \
        "$OWNER_PORT" "$OWNER_PID"
      exit 0
    fi
  elif [ "$OWNER_PID" = "$STARTED_PID" ]; then
    # Another app install started this Ferrum. It is never stopped from here.
    if [ "${NOT3_NEEDS_PAIRING:-0}" = "1" ]; then
      printf '{"step":"cannot-pair","port":%s,"pid":%s}\n' "$OWNER_PORT" "$OWNER_PID"
      exit 0
    fi
    adoptable
  else
    case "$(command_line "$OWNER_PID")" in
      *"$NOT3_HOME/runtime/versions/"*)
        if [ "${NOT3_STOP_ELECTRON:-0}" != "1" ]; then
          printf '{"step":"electron-server","port":%s,"pid":%s,"serverVersion":"%s"}\n' \
            "$OWNER_PORT" "$OWNER_PID" "$(json_string "$OWNER_VERSION")"
          exit 0
        fi
        stop_server "$OWNER_PID" electron
        ;;
      *) adoptable ;;
    esac
  fi
fi

# 4. Install. Never consume a staging file left over from an earlier, interrupted launch
# until this launch has supplied the digest for the probed architecture.
need_binary() {
  printf '{"step":"need-binary","os":"%s","arch":"%s"}\n' "$OS" "$ARCH"
  exit 0
}
digest() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum <"$1" | cut -d ' ' -f 1
  else
    shasum -a 256 <"$1" | cut -d ' ' -f 1
  fi
}
fetch_archive() {
  # Bound the time holding the launch lock. A missing downloader, proxy failure or slow
  # connection hands the transfer back to the desktop.
  if command -v curl >/dev/null 2>&1; then
    curl -q -fsSL --connect-timeout 8 --max-time 90 --proto '=https' -o "$1" "$NOT3_RELEASE_URL"
  elif command -v wget >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1; then
    timeout 90 wget -q -T 8 -t 1 -O "$1" "$NOT3_RELEASE_URL"
  else
    return 1
  fi
}
if [ ! -x "$BINARY" ] || [ "$INSTALLED_PLATFORM" != "$PLATFORM" ]; then
  command -v sha256sum >/dev/null 2>&1 || command -v shasum >/dev/null 2>&1 || fail "Ferrum installation needs sha256sum or shasum."
  [ -n "$NOT3_SHA256" ] || need_binary
  if [ -n "$NOT3_SFX_SHA256" ]; then
    ARCHIVE="$LOCK/ferrum.sfx"
    if [ -n "$NOT3_RELEASE_URL" ]; then
      (ulimit -f 262144 && fetch_archive "$ARCHIVE") || need_binary
    else
      [ -f "$STAGED.sfx" ] || need_binary
      mv "$STAGED.sfx" "$ARCHIVE"
    fi
    [ -f "$ARCHIVE" ] && [ ! -L "$ARCHIVE" ] || need_binary
    if [ "$(digest "$ARCHIVE")" != "$NOT3_SFX_SHA256" ]; then
      rm -f "$ARCHIVE"
      [ -z "$NOT3_RELEASE_URL" ] || need_binary
      fail "The pushed Ferrum archive does not match its pinned sha256."
    fi
    # Execute only the pinned package, inside the private launch directory.
    chmod 700 "$ARCHIVE"
    if ! (ulimit -f 524288 && "$ARCHIVE" --stdout </dev/null >"$LOCK/ferrum"); then
      rm -f "$ARCHIVE"
      fail "Could not decompress the Ferrum archive."
    fi
    rm -f "$ARCHIVE"
  else
    [ -f "$STAGED" ] || need_binary
    mv "$STAGED" "$LOCK/ferrum"
  fi
  ACTUAL="$(digest "$LOCK/ferrum")"
  if [ "$ACTUAL" != "$NOT3_SHA256" ]; then
    fail "The Ferrum binary has sha256 $ACTUAL, not the pinned $NOT3_SHA256. It was deleted."
  fi
  PARTIAL="$VERSIONS_DIR/.$NOT3_COMMIT.$$"
  rm -rf "$PARTIAL" "$VERSIONS_DIR/$NOT3_COMMIT"
  mkdir -p "$PARTIAL"
  mv "$LOCK/ferrum" "$PARTIAL/ferrum"
  chmod 755 "$PARTIAL/ferrum"
  printf '%s\n' "$PLATFORM" >"$PARTIAL/platform"
  mv "$PARTIAL" "$VERSIONS_DIR/$NOT3_COMMIT"
  printf '{"step":"install","path":"%s"}\n' "$(json_string "$BINARY")"
fi

# 5. Backup: before the first Ferrum launch on a data folder that already has a database. With a
# database folder, the database is there once Ferrum has moved it, and in userdata until then.
guard_database
DATABASE="$USERDATA/statev2.sqlite"
if [ -n "$DATABASE_DIR" ] && [ -f "$DATABASE_DIR/statev2.sqlite" ]; then
  DATABASE="$DATABASE_DIR/statev2.sqlite"
fi
MARKER="$USERDATA/tauri-backup-$NOT3_MIGRATION.done"
BACKUP=""
if [ -f "$DATABASE" ] && [ ! -f "$MARKER" ]; then
  (umask 077 && mkdir -p "$USERDATA/backups")
  # Preserve earlier copies and avoid stale WAL files on a same-second retry.
  STEM="$USERDATA/backups/statev2-$(date -u +%Y%m%d-%H%M%S)"
  BACKUP="$STEM.sqlite"
  NUMBER=0
  backup_name_taken() {
    for ENDING in "" -wal -shm -journal .partial -wal.partial -shm.partial; do
      if [ -e "$1$ENDING" ] || [ -L "$1$ENDING" ]; then
        return 0
      fi
    done
    return 1
  }
  while backup_name_taken "$BACKUP"; do
    NUMBER=$((NUMBER + 1))
    BACKUP="$STEM-$NUMBER.sqlite"
  done
  # Each file is written under a .partial name, flushed, then renamed, the database last: a name
  # without .partial is a whole copy, and a copy that fails leaves none.
  drop_partial_backup() {
    rm -f "$BACKUP.partial" "$BACKUP-wal.partial" "$BACKUP-shm.partial"
    [ -f "$BACKUP" ] || rm -f "$BACKUP-wal" "$BACKUP-shm"
  }
  flush() {
    sync -f "$1" 2>/dev/null || sync
  }
  copy_partial() {
    (umask 077 && cp "$1" "$2.partial") && chmod 600 "$2.partial" && flush "$2.partial"
  }
  copy_partial "$DATABASE" "$BACKUP" || { drop_partial_backup; fail "Could not copy $DATABASE to $BACKUP."; }
  for SUFFIX in -wal -shm; do
    if [ -f "$DATABASE$SUFFIX" ]; then
      copy_partial "$DATABASE$SUFFIX" "$BACKUP$SUFFIX" ||
        { drop_partial_backup; fail "Could not copy $DATABASE$SUFFIX to $BACKUP$SUFFIX."; }
    fi
  done
  for SUFFIX in -wal -shm; do
    if [ -f "$BACKUP$SUFFIX.partial" ]; then
      mv "$BACKUP$SUFFIX.partial" "$BACKUP$SUFFIX" || { drop_partial_backup; fail "Could not finish $BACKUP$SUFFIX."; }
    fi
  done
  mv "$BACKUP.partial" "$BACKUP" || { drop_partial_backup; fail "Could not finish $BACKUP."; }
  printf '%s\n' "$BACKUP" >"$MARKER"
  printf '{"step":"backup","path":"%s"}\n' "$(json_string "$BACKUP")"
fi

# 6. Migrate: Ferrum migrates a home part of the way to NOT3_MIGRATION and refuses any other, so
# the flag goes to every launch. It is handed the copy just taken, or takes its own. Until a server
# at this migration has answered once, it gets far longer to answer: a stop part of the way throws
# away the migration in progress.
OPENED="$USERDATA/tauri-opened-$NOT3_MIGRATION.done"
set --
if [ "${NOT3_MIGRATE:-0}" = "1" ]; then
  set -- --migrate-database
  if [ -n "$BACKUP" ]; then
    set -- "$@" --database-backup "$BACKUP"
  fi
  if [ -f "$DATABASE" ] && [ ! -f "$OPENED" ]; then
    READY_WAIT_TICKS="$MIGRATE_WAIT_TICKS"
  fi
fi
# Ferrum copies the database into an empty database folder, from userdata or from its live backup,
# before it answers. On a network file system that takes far longer than a start.
if [ -n "$DATABASE_DIR" ] && [ ! -f "$DATABASE_DIR/statev2.sqlite" ] &&
  { [ -f "$USERDATA/statev2.sqlite" ] || [ -f "$LIVE_BACKUP" ]; }; then
  READY_WAIT_TICKS="$MIGRATE_WAIT_TICKS"
fi
if [ -n "$DATABASE_DIR" ]; then
  (umask 077 && mkdir -p "$DATABASE_DIR") || fail "Could not create the database folder $DATABASE_DIR."
  set -- "$@" --database-dir "$DATABASE_DIR"
fi

# 7. Launch, detached from this session, with the bootstrap JSON on a pipe that closes after it.
mkdir -p "$STATE_DIR"
rm -f "$STATE_DIR/pid" "$LOG_FILE"
(umask 077 && : >"$LOG_FILE")
DETACH=""
if command -v setsid >/dev/null 2>&1; then
  DETACH="setsid"
fi
printf '{"host":"127.0.0.1","port":0,"desktopBootstrapToken":"%s"}\n' "$NOT3_BOOTSTRAP_TOKEN" | {
  exec 3<&0
  # A background command reads /dev/null unless it is told otherwise, hence <&3.
  $DETACH nohup "$BINARY" --bootstrap-fd 0 --base-dir "$NOT3_HOME" --mode desktop --no-browser true \
    "$@" <&3 3<&- >>"$LOG_FILE" 2>&1 &
  printf '%s\n' "$!" >"$STATE_DIR/pid"
}
SERVER_PID="$(cat "$STATE_DIR/pid")"
printf '%s\n' "$NOT3_LAUNCHER_ID" >"$STATE_DIR/launcher"
printf '%s\n' "$NOT3_COMMIT" >"$STATE_DIR/commit"
printf '%s\n' "$DATABASE_DIR" >"$STATE_DIR/database-dir"

# Ferrum publishes its runtime record, with the port it bound, once it answers.
TICKS=0
until [ "$(runtime_field pid)" = "$SERVER_PID" ]; do
  if ! running "$SERVER_PID"; then
    printf 'Ferrum exited before it was ready. The end of %s:\n' "$LOG_FILE" >&2
    tail -n 40 "$LOG_FILE" >&2 2>/dev/null || true
    rm -f "$STATE_DIR/pid"
    exit 1
  fi
  if [ "$TICKS" -ge "$READY_WAIT_TICKS" ]; then
    kill "$SERVER_PID" 2>/dev/null || true
    rm -f "$STATE_DIR/pid"
    fail "Ferrum did not become ready. Its log is $LOG_FILE."
  fi
  TICKS=$((TICKS + 1))
  nap
done
if [ "${NOT3_MIGRATE:-0}" = "1" ]; then
  : >"$OPENED"
fi
prune_versions
printf '{"step":"ready","kind":"managed","port":%s,"pid":%s,"reused":false}\n' \
  "$(runtime_field port)" "$SERVER_PID"
