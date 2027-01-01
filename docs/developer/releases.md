# Releases

How Not3 Code releases are built, signed and published, and how installed apps update
themselves.

## Overview

- `.github/workflows/release.yml` builds a release when a `v*` tag is pushed (or by hand, with
  a version). It builds the pinned Ferrum per target, then the app with `tauri-action`, into a
  draft GitHub release of this repository.
- Release assets are named `Not3-Code_<os>-<arch><ext>` (for example `Not3-Code_macos-arm64.dmg`,
  `Not3-Code_windows-x64-setup.exe`, `Not3-Code_linux-x64.AppImage`), from the `os` and `arch`
  labels of the `publish-tauri` matrix and tauri-action's `releaseAssetNamePattern`. The names
  carry no version, so the download table in `README.md` can link to
  `releases/latest/download/<name>`. The release body has the same table, linked to its own tag.
  Renaming an asset or adding a target means updating both tables.
- The same workflow publishes Ferrum to npm as `@not3code/not3` (`npx @not3code/not3`); see
  [npm-release.md](./npm-release.md).
- `.github/workflows/ci.yml` runs every code check (typecheck, lint, JS, script and Rust tests,
  clippy, format, pinned-ledger drift) on parallel `ubuntu-latest` jobs for pull requests and
  pushes to `main`. JS tests replay unchanged packages from the Vite Task cache
  ([testing.md](./testing.md#test-cache)).

## Runner allocation retries

After a failed release or release cache build, `retry-runner-failures.yml` checks the job
annotations on Ubuntu. It retries failed jobs and their dependents up to three times when
every unsuccessful, non-skipped job had no runner, ran no steps and has GitHub's hosted
runner allocation error. A capacity warning alone is insufficient. A newer run of the same
workflow or a manual rerun supersedes a pending retry. After four attempts, inspect the
annotations and use **Re-run failed jobs** once capacity returns.

## Runners

All Linux jobs use GitHub-hosted runners. [CI](../../.github/workflows/ci.yml) runs on
`ubuntu-latest` for pushes to `main` and pull requests, including forks. The release and
release cache workflows also use GitHub's Ubuntu images for Linux builds and Windows
cross-compilation. Only jobs requiring Apple's tools run on macOS.

| Build | Runner | Why |
| --- | --- | --- |
| macOS arm64 dmg, macOS x64 dmg | `macos-26` (one job each; x64 cross-built) | dmg, codesign and notarization need macOS |
| Windows NSIS | `ubuntu-latest`, `cargo-xwin` (`tauri build --runner cargo-xwin`, `ferrum:build --runner xwin`) | Linux cross build; NSIS only, experimental in Tauri |
| Linux x64 / arm64 AppImage and deb | `ubuntu-22.04` / `ubuntu-22.04-arm` | oldest glibc, so the AppImage runs on more distributions |
| Remote Ferrum (macOS arm64 / x64) | `macos-26` | native arm64, cross-built Intel, also used as app sidecars |
| Remote Ferrum (musl x64 / arm64) | `ubuntu-latest` / `ubuntu-24.04-arm` | static binaries, glibc version does not matter |
| `latest.json` feed, CI checks | `ubuntu-latest` | |

Rust toolchain: one channel for everything, `1.100.1`, set in the root `rust-toolchain.toml`.
Ferrum's own `rust-toolchain.toml` (our fork, `main` branch) pins the same channel, and
`scripts/build-ferrum.ts` refuses to build when the two differ. It also installs that channel with
rustup and sets `RUSTUP_TOOLCHAIN` for the Ferrum build, so a mise or system `cargo` first on PATH
cannot swap the version. Workflows install Rust with `rustup toolchain install`, which reads the
file, so bumping Rust means changing both files (and moving the Ferrum pin) and nothing else.

The build also compares Ferrum's advertised server version and database migration with
`contract` and `database_migration` in `ferrum.pin.toml`. Before writing the desktop
preflight constants, it checks that the combined ledger runs in order from 1 to the
advertised head and that any migration floor precedes the reference schema's head.

Build caches: GitHub scopes an Actions cache to the ref that saved it, and a tag run can restore
only from its own tag or from `main`. A cache saved by release `v0.1.5` is never read by `v0.1.6`.
So `release-cache.yml` builds every release target on `main` (`tauri build --no-bundle`, plus the
Ferrum binaries) and saves the Rust (`shared-key: release-<target>`) and Ferrum caches there; the
tag run in `release.yml` only restores them. It runs when `Cargo.lock`, the toolchain or the Ferrum
pin changes on `main`, and twice a week so GitHub does not evict the caches after 7 days unused.
Keep its matrix, `env` block and cache keys in step with `release.yml`. After moving the Ferrum pin,
let that run finish before pushing the release tag, or the release rebuilds Ferrum from source.

Windows code signing, when added, must use a Linux signer (for example `osslsigncode` or
`relic`), not `signtool`.
- Installed apps check `https://github.com/HernandoR/not3-rs/releases/latest/download/latest.json`
  (`plugins.updater.endpoints` in `src-tauri/tauri.conf.json`). The bridge's `updates` group
  (`src-tauri/src/commands/updates.rs`) wraps the updater plugin.
- Builds without the signing key work and produce installers; they only lack the updater
  artifacts, and an app built without the public key reports updates as unavailable.

## Signing key: what the repository owner sets up

The updater verifies every download against a minisign public key compiled into the app. The
key pair is the owner's; it is never committed.

1. Generate the pair once, with a password:

   ```bash
   pnpm tauri signer generate -w ~/.tauri/not3code.key
   ```

   This writes the private key to `~/.tauri/not3code.key` and the public key to
   `~/.tauri/not3code.key.pub`. Keep both: losing the private key means installed apps can never
   verify another update and users must reinstall.

2. In the GitHub repository settings (Settings → Secrets and variables → Actions), add:

   | Name                                 | Kind     | Value                                            |
   | ------------------------------------ | -------- | ------------------------------------------------ |
   | `TAURI_SIGNING_PRIVATE_KEY`          | Secret   | The contents of `~/.tauri/not3code.key`          |
   | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Secret   | The password from step 1                         |
   | `TAURI_UPDATER_PUBKEY`               | Variable | The contents of `~/.tauri/not3code.key.pub`      |

   The public key is a variable, not a secret: it is public, and it ends up in every app.

3. Nothing else changes. `tauri.conf.json` keeps `"pubkey": ""` and
   `"createUpdaterArtifacts": false`, so a local `pnpm tauri build` needs no key. When the
   secret and the variable are both set, the release workflow writes a config overlay that sets
   the public key and turns updater artifacts on, and passes it to `tauri build --config`. When
   either is missing, the workflow warns and the release has no updater artifacts.

To build a signed, updatable app locally, export the private key and pass the same overlay:

```bash
export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/not3code.key)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD='...'
pnpm tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":true},\"plugins\":{\"updater\":{\"pubkey\":\"$(cat ~/.tauri/not3code.key.pub)\"}}}"
```

## macOS code signing

`tauri.conf.json` sets `"signingIdentity": "-"`: an ad-hoc signature. That keeps local builds
and forks building with no certificate, but an ad-hoc signature is only a hash of the build. Each
release is then a different app to macOS:

- Keychain trusts an app by its code identity, so after every update the app asks for the login
  password before it can read the credentials it saved (`src-tauri/src/credentials.rs`).
- Launch Services and the Dock can treat the update as a new app and show a second tile.

The release workflow fixes this by signing every macOS build with the same certificate. A
self-signed certificate is enough: the code identity becomes "bundle ID + this certificate",
which stays the same across releases. It needs no Apple Developer Program membership. It does not
notarize, so Gatekeeper still warns on the first launch of a download (System Settings → Privacy
& Security → Open Anyway).

The step "Import macOS signing certificate" imports the certificate into a temporary keychain,
trusts it for code signing, checks that `codesign` can use it, and sets `APPLE_SIGNING_IDENTITY`
to its SHA-1. Tauri prefers that variable over `signingIdentity` in the config. Tauri's own
`APPLE_CERTIFICATE` import is not used, because it only finds Apple-issued certificates
("Developer ID Application: ..." and similar). Without the secrets, the step warns and the build
stays ad-hoc signed.

### Certificate: what the repository owner sets up

1. Run, signed in to 1Password (`op`) and GitHub (`gh`):

   ```bash
   scripts/macos-signing-cert.sh
   ```

   The first run creates the self-signed certificate ("Not3 Code Self-Signed", ten years) and
   stores the `.p12`, its generated password and the public certificate in the 1Password item
   "Not3 Code macOS signing certificate" (vault `Private`; change with `OP_VAULT` and
   `OP_ITEM_TITLE`). It then sets the repository secrets `MACOS_SIGNING_CERTIFICATE` (the `.p12`,
   base64) and `MACOS_SIGNING_CERTIFICATE_PASSWORD` from that item. The key is written only to a
   temporary directory, deleted on exit.

2. Later runs find the item and only set the secrets again, for example after a secret was
   deleted. The script never replaces the certificate: a new certificate is a new code identity,
   and every user re-authorizes Keychain once more. Keep the 1Password item.

3. Check a release: `codesign -dv --verbose=4 "/Applications/Not3 Code.app"` shows
   `Authority=Not3 Code Self-Signed` instead of `Signature=adhoc`. The first signed release asks
   for Keychain access once more (choose "Always Allow"); later releases do not.

Moving to an Apple Developer ID later (notarized, no Gatekeeper warning) changes the code
identity once more. Use Tauri's `APPLE_CERTIFICATE`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
`APPLE_PASSWORD` and `APPLE_TEAM_ID` for that, and remove this step.

### Installing over the Electron app

The Electron app (`Not3 Code (Beta).app`) and this app have the same bundle ID,
`io.github.hernandor.not3code`, but different bundle names, so copying this app to Applications
does not replace the Electron one. With both installed, plus disk images left mounted from earlier
installs, Launch Services has several bundles for one ID and the Dock attaches to the wrong one.
The release notes tell users to remove the Electron app and eject the disk image. To clean up a
Mac that already has duplicates:

```bash
for v in /Volumes/Not3\ Code*; do hdiutil detach "$v"; done
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister \
  -kill -r -domain local -domain system -domain user
killall Dock
```

## Compressed updates

Stable and Beta use the same signed full packages. `scripts/release-desktop.sh` runs
inside the Tauri action before upload. Keep the native formats so installed clients can
upgrade without a transition release.

| Target | Updater payload |
| --- | --- |
| macOS | Keep the smaller of Tauri's `.app.tar.gz` and gzip level 9 over the identical tar stream. Sign the replacement with the app version. Manual DMGs stay separate. |
| Linux | Use Zstandard for AppImage SquashFS and xz for deb data before Tauri signs them. Apply the deb compression config only at bundle time. |
| Windows | Use LZMA inside the signed NSIS installer. |

Before publishing the migration fields or copying the Beta feed, `scripts/verify-update-feed.jq`
checks both the generic platform keys and installer-specific keys against this release's
asset URLs and requires a signature for each. The updater verifies the actual bytes before
installation. After a failed install the updater keeps the verified package for retry and blocks new checks.

### Remote Ferrum self-extractors

For SSH to macOS, the desktop downloads the plain `ferrum-aarch64-apple-darwin` or
`ferrum-x86_64-apple-darwin` release asset and verifies it before pushing it over SSH.
The host verifies it again before installation. Both digests come from the remote build
before app signing. A release needs both assets attached alongside the Linux files.

CI publishes each Linux musl binary alongside `ferrum-<target>.sfx`. On each architecture
`scripts/ferrum-sfx/build.sh` verifies the pinned [Zstandard release](https://github.com/facebook/zstd/releases/tag/v1.5.7),
generates its single-file decoder (`zstddeclib.c`) and statically links it with musl and
a read-only Zstd level 19 frame. The package streams a single executable to stdout with
`--stdout` and includes the upstream BSD license via `--license`. The host needs no
installed Zstd or root privileges. The release build checks static linking, the license
and a byte-for-byte round trip before upload.

The desktop embeds the SHA-256 digests of the executable and self-extractor under
`"<target>"` and `"<target>.sfx"` in the pin. When the host needs a binary it reports
its architecture and gets one chance to download the package directly via HTTPS. On
failure the desktop downloads, verifies, caches and pushes the package via SSH or WSL.
The launcher verifies the package **before executing it**, checks the exit status and
verifies the extracted binary before installation. Older pins and unavailable compressed
downloads retain the plain binary path. A failed extraction stops installation.

### Measuring a release

For each target compare the same build with the previous packaging settings. Record bytes
on the wire and elapsed time from download through extraction and restart on the same
machine and connection. Exercise both feeds with a previously released client, check that
the install prompt still appears, and reject a modified package before replacing the app.
For remote installs also test a host without GitHub access and check the staging transfer.

Offline measurements on v0.2.3-beta.5, with identical decompressed contents:

| Sample | Original bytes | Repacked bytes | Change |
| --- | ---: | ---: | ---: |
| Linux x64 Ferrum, Zstd -19 including extractor | 98,151,832 | 25,065,592 | −74.5% |
| Linux arm64 Ferrum, Zstd -19 including extractor | 84,653,088 | 22,284,352 | −73.7% |
| Linux x64 deb, replacing only data.tar.gz with xz level 6 | 133,975,370 | 119,487,478 | −10.8% |
| macOS arm64 updater, gzip -9 | 127,966,882 | 126,553,697 | −1.1% |

The Ferrum samples used Alpine musl containers. On the test Mac, decoding the deb data in memory
took 0.23 s for gzip and 1.08 s for xz. Measure the final signed CI outputs and end-to-end
upgrade time separately.

## The update feed and the database migration

`tauri-action` merges each platform's entry into the release's `latest.json`. A last job,
`updater-feed`, then adds two fields about the Ferrum the release bundles:

- `ferrumMigration`: the oldest home migration that Ferrum opens. That is the level it migrates
  from (`PINNED_MIGRATES_FROM` in `src-tauri/src/home/ledger_pin.rs`), or its own
  `database_migration` when it never migrates.
- `ferrumDatabaseMigration`: its `database_migration` from `ferrum.pin.toml`, the newest home it
  opens. Feeds before v0.1.8 do not have it.

The app offers an update only when it can open the home the running build uses: `ferrumMigration`
is present and not above the running build's `PINNED_MIGRATION`, and `ferrumDatabaseMigration`,
when present, is not below it. Otherwise the check ends in an error that names the update and the
migration levels.

Builds up to v0.1.7 read only `ferrumMigration`, as "the update's migration", and require it to be
at most their own (121). Publishing the oldest level the update opens there is what lets them
update to a release that migrates their home forward: v0.1.8 bundles Ferrum at 133 that migrates
from 119, so its feed says `ferrumMigration: 119, ferrumDatabaseMigration: 133`, and v0.1.7 offers
it. The first start of the new build backs the home up and migrates it (below). After that the home
is at the new level, so going back to the earlier build means restoring that backup.

### Migrating a home to the pinned migration

With `--migrate-database`, the fork upgrades a home to the pinned migration when its ledger is
an exact prefix of the pinned ledger and ends at `OLDEST_MIGRATABLE`
(`src/statev2/migrate.rs` in Ferrum) or later. Each migration runs in its own
transaction and is recorded with upstream's id and name. Ferrum refuses every other ledger
unchanged. `scripts/build-ferrum.ts` reads `OLDEST_MIGRATABLE` from the pinned checkout into
`PINNED_MIGRATES_FROM` in `src-tauri/src/home/ledger_pin.rs` (`None` for a Ferrum that never
migrates).

- For a local home the pre-flight returns `Migrate { from, to, backup }`. It first
  copies the database to `userdata/backups/statev2-before-migration-<from>-to-<to>-<stamp>.sqlite`.
  The SQLite backup API preserves message rowids and committed WAL pages. A retry
  checks the starting ledger and the checksums of the source, WAL and snapshot in
  `userdata/backup-checksums/`. If the check fails, it takes a fresh copy. It writes the
  `tauri-backup-<to>.done` marker, so the migrated home is not copied again. The sidecar starts
  Ferrum with `--migrate-database --database-backup <copy>` and gives it an hour to answer instead
  of three minutes. A migrating start that stops before it answers is not restarted: the
  blocking screen names both levels and the newest intact copy at the lowest starting level.
  This preserves changes between retries at the same level. The launcher skips file names
  with old SQLite side files and publishes without overwriting an existing copy.
  Migrations that finished are kept. The next launch continues from there after a new copy.
- For SSH and WSL, the remote shell parses one complete compound command before
  probing or touching the home. A truncated command cannot start a migration, and
  an early probe result cannot close a small input pipe while it is still being written.
  The launcher cannot read the ledger, so with `NOT3_MIGRATE=1` it passes
  `--migrate-database` to every launch and lets Ferrum apply the same rule. It hands over the copy
  it took on the first launch at this migration (`--database-backup`); on later launches Ferrum
  takes its own copy beside the database if it has something to migrate. Until a server at this
  migration has answered once (`tauri-opened-<migration>.done`), the launcher waits up to an hour
  for it instead of a minute.
- A home below `PINNED_MIGRATES_FROM`, a ledger that is not the start of the pinned one, and a
  newer home still get the blocking screen, with nothing changed.

Managed launches clear inherited database and migration overrides. The pinned
server checks that a supplied backup is independent of the live database and
contains the same schema, committed rows and message rowids. With a separate
database directory it checks the ledger before moving either database. Regular
startup at the pinned migration skips the backup comparison.

If a 0.1.15 installation used an external database directory, keep the original
folder configured when upgrading. An old launcher could also inherit this setting
from a login shell. Current launchers ignore those environment variables. When a
default database is missing but a moved copy, live backup, orphaned SQLite file
or evidence of an earlier managed deployment remains, startup stops before
creating an empty database. A missing folder with no surviving records may still
look like a new installation.

For SSH and WSL, point **Database folder** at the previous directory. To move
back to the default folder, stop every server using it, preserve both directories
and restore a consistent pair of the original `statev2.sqlite` and
`ferrum-private.sqlite` (if present) under `userdata`. Include committed WAL data
in the restored copies. Ferrum also takes the server ownership lock for a separate
database directory. An active owner prevents a move or migration and returns
exit 78. Never delete a live lock.

The [0.1.18 server upgrade](./t3-0.1.18.md) takes an existing 0.1.15 database from
133 to 185. The update feed should advertise `ferrumMigration` 119 and
`ferrumDatabaseMigration` 185. For a smoke test start the old server in an isolated
home, create a project and thread, then stop it before launching the new build on the
same home. Verify the saved copy opens at 133, the original opens at 185, the thread
survives and an ordinary restart creates no second pre-migration copy.

On macOS and Linux the opt-in tests below run both the desktop supervisor and the
SSH/WSL launcher script against two local executables. They use separate temporary
homes, check the integrity and full ledgers of the original, backup and upgraded
databases, and verify that restarting or reconnecting needs no second backup.
The launcher also replaces a running older server. These tests do not require
an SSH endpoint. Use the executable from each build before the self-extractor step.

```sh
pnpm run bridge:build
pnpm run ferrum:build
export NOT3_TEST_OLD_FERRUM=/absolute/path/to/0.1.15/ferrum
export NOT3_TEST_NEW_FERRUM="$PWD/src-tauri/binaries/ferrum-$(rustc --print host-tuple)"
cd src-tauri
SHELL=/usr/bin/false cargo test --locked --lib -- --include-ignored --test-threads=1 \
  upgrades_a_real_ferrum_home_once a_0_1_15_home_migrates_with_the_default_pin
```

### Historical upgrade to 133

v0.1.8 moved the pin from migration 121 to 133. Builds up to v0.1.7 (121) are not offered it, and
that behavior cannot change in builds already shipped. With a Ferrum that migrates from 119
pinned, a v0.1.8 installed by hand on a home at 119, 120 or 121 copies the database and migrates
it to 133 (122 to 133 are ported from T3 Code v0.1.15). With the pin at a Ferrum that never
migrates, the blocking screen says the data is at 121, this version opens only 133, and nothing
was changed.

## Version rule

Every release bumps the version, also a release that only changes the bundled Ferrum: the
Windows NSIS installer does not replace the sidecar binary on a same-version reinstall
(tauri-apps/tauri#15134).

Semantic versioning (`v1.0.0`); `package.json`, `src-tauri/Cargo.toml` and
`src-tauri/tauri.conf.json` carry the same version. `pnpm run release:prepare v1.0.0` checks
the tree, runs `pnpm run check:all` and writes the three versions.

## Release process

```bash
pnpm run release:prepare v0.2.0
# commit, tag v0.2.0, push the tag
```

The workflow then:

1. builds Ferrum and the app for macOS (Apple silicon and Intel, one dmg each), Windows (NSIS,
   per-user install, cross-built on Linux) and Linux x64 and arm64 (AppImage and deb);
2. first builds and uploads both Darwin binaries for SSH and the static musl Ferrum binaries (`ferrum-x86_64-unknown-linux-musl`,
   `ferrum-aarch64-unknown-linux-musl`) that SSH and WSL installs push to remote hosts. Every app
   build waits for them and writes their sha256 into the `[sha256]` table of `ferrum.pin.toml`
   before compiling, because the app refuses to install a remote binary whose digest it does
   not carry;
3. adds `ferrumMigration` and `ferrumDatabaseMigration` to `latest.json`.

Check the draft release, then publish it. `releases/latest` only follows published releases.

## Beta releases

A version with a pre-release part is a Beta release:

```bash
pnpm run release:prepare v0.2.0-beta.1
# commit, tag v0.2.0-beta.1, push the tag
```

The workflow builds it like any release, with two differences:

- it publishes the release as a GitHub **prerelease** at once instead of leaving a draft, so
  installed apps can download it. `releases/latest`, the README links and Stable apps ignore it;
- the `updater-feed` job also copies its `latest.json` to the fixed `updater-beta` release,
  which it creates on the first Beta. The Beta channel reads
  `https://github.com/HernandoR/not3-rs/releases/download/updater-beta/latest.json`.

On the Beta channel the app checks both feeds and offers the newer update, so a stable release
past the last Beta reaches Beta users too. Stable releases do not touch `updater-beta`.
`BETA_FEED_TAG` in `src-tauri/src/commands/updates.rs` and in `release.yml` must name the same
release; a Rust test checks it.

## How the app updates

Enabled desktop builds check after 15 seconds, hourly, after a missed timer tick
such as a system sleep, and when the channel changes. Manual checks share the same
in-flight guard. Switching channels invalidates previous checks, even after switching back.
Automatic checks never download or install a build.

Before the stable and beta feeds are published, `scripts/release-summary.ts` reads the
first-parent history since the previous tag (previous stable tag for a stable build).
The optional `releaseSummary` carries the offered version, up to 12 change titles and
the total count. The app ignores mismatched or missing notes. The installation guide
in the ordinary `notes` field stays separate.

- **Check** (`checkForUpdate`): reads `latest.json`, compares the version, and applies the
  migration rule above.
- **Download** (`downloadUpdate`): fetches the platform's artifact and verifies its signature;
  progress reaches the UI through the `update-state` event.
- **Install** (`installUpdate`): the UI asks the user first, because running turns are
  interrupted. The shell then stops the local Ferrum, installs the update and relaunches. On
  Windows the installer takes over and the app exits. If the install fails, the local server
  starts again.
- Development builds and builds without the public key report `status: "disabled"`.
- The channel is Stable (`latest`) or Beta (`nightly` on the wire, a name the UI's contract
  keeps). The shell saves it in `~/.not3/userdata/update-channel`. Switching drops an update
  found on the other channel; a download already under way or finished is kept.
- Beta and Stable share one database track: the migration rule above guards every update on
  either channel, so there is no guarded track switch as in the Electron app.

## Troubleshooting

| Issue                                 | Cause                                                                    |
| ------------------------------------- | ------------------------------------------------------------------------ |
| Workflow warns "no updater artifacts" | `TAURI_SIGNING_PRIVATE_KEY` secret or `TAURI_UPDATER_PUBKEY` variable    |
| Updates "unavailable" in the app      | The app was built without the public key, or is a development build     |
| "does not state its database migration" | `latest.json` lacks `ferrumMigration`: the `updater-feed` job failed    |
| Signature error on download           | The public key in the app does not match the key that signed the release |
| macOS asks for the Keychain password after every update | The build is ad-hoc signed: `MACOS_SIGNING_CERTIFICATE` is not set |
| A second Dock tile after an update    | The Electron app or a mounted disk image shares the bundle ID; see "Installing over the Electron app" |
