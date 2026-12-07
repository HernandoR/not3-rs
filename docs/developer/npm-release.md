# npm release: `npx not3code`

Each release publishes the Ferrum server to npm, so `npx not3code` starts a Not3 Code server on any
machine, for example a VPS that the desktop app then connects to. It replaces upstream's `npx t3`
package and the `t3.codes` installer.

## Packages

| Package                        | Contents                                                        | Built from              |
| ------------------------------ | --------------------------------------------------------------- | ----------------------- |
| `not3code`                     | `bin/not3code.js` launcher, `lib/platforms.js`, README, license | `npm/not3code/`         |
| `@hernandor/not3-darwin-arm64` | Ferrum for `aarch64-apple-darwin`                               | `publish-tauri` sidecar |
| `@hernandor/not3-darwin-x64`   | Ferrum for `x86_64-apple-darwin`                                | `publish-tauri` sidecar |
| `@hernandor/not3-linux-x64`    | Ferrum for `x86_64-unknown-linux-musl`                          | `build-ferrum-remote`   |
| `@hernandor/not3-linux-arm64`  | Ferrum for `aarch64-unknown-linux-musl`                         | `build-ferrum-remote`   |
| `@hernandor/not3-win32-x64`    | Ferrum for `x86_64-pc-windows-msvc`                             | `publish-tauri` sidecar |

- Every package has the release version (the `v*` tag without the `v`), license MIT and
  `repository.url` `git+https://github.com/HernandoR/not3-rs.git`, which npm provenance checks
  against the workflow's repository.
- A platform package holds only `bin/not3code-server` (`.exe` on Windows), Ferrum's MIT license
  (`npm/platform/LICENSE`, copied from Ferrum) and a README. Its `os` and `cpu` fields make npm
  install it only on a matching machine.
- `not3code` lists every platform package in `optionalDependencies`, pinned to its own version, and
  has no other dependencies. Its `bin` is `not3code`. The launcher resolves
  `@hernandor/not3-<process.platform>-<process.arch>` and runs its binary with the same arguments
  and stdio, exits with the binary's exit code, forwards `SIGINT`, `SIGTERM`, `SIGHUP`, `SIGQUIT`
  (and `SIGBREAK` on Windows), and dies by the same signal as the binary. On a platform without a
  package, or when the optional dependency was omitted, it prints the supported platforms and exits 1.
- Linux uses the static musl builds, so the package runs on any distribution.
- The platform table lives in one place, `npm/not3code/lib/platforms.js`. The launcher, the
  assembly script and the tests all read it. Adding a platform means adding a row there and
  uploading its binary as a `ferrum-npm-<target>` artifact in `release.yml`.

## Assembling locally

```sh
pnpm run ferrum:build                     # src-tauri/binaries/ferrum-<host triple>
pnpm run npm:assemble --binaries <dir> --version v0.1.3 --out <out> [--target <triple>]... [--pack]
```

`<dir>` holds binaries named as the release names them, `ferrum-<triple>` (`.exe` on Windows).
`--target` builds only some platform packages (the launcher still lists all of them); without it a
missing binary is an error. `--pack` also writes the tarballs. `<out>/packages.json` lists the
packages in publish order with the version and the dist-tag.

To try the launcher with a host build, copy the binary to the name of the matching musl target,
assemble with `--target` and `--pack`, then in an empty directory run
`npm install <out>/hernandor-not3-linux-x64-<v>.tgz <out>/not3code-<v>.tgz` and `npx not3code --help`.
npm skips the other platform packages, which do not exist on the registry yet or do not match.

Tests: `node --test scripts/assemble-npm.test.ts scripts/npm-launcher.test.ts` (part of
`pnpm run test:scripts`).

## How the release publishes

`.github/workflows/release.yml`:

1. `publish-tauri` uploads the macOS and Windows Ferrum sidecars as `ferrum-npm-<target>` artifacts
   right after building them. `build-ferrum-remote` uploads the two musl binaries the same way.
2. `publish-npm` runs after both jobs succeed. It downloads the `ferrum-npm-*` artifacts, runs
   `scripts/assemble-npm.ts --pack`, then publishes the five platform packages and `not3code`
   last, each with `npm publish --provenance --access public --tag <tag>`.
3. The dist-tag is `next` for a prerelease (a version with a `-`, for example `v0.2.0-rc.1`) and
   `latest` otherwise. `npx not3code` takes `latest`; `npx not3code@next` takes the prerelease.
4. A package whose version is already on npm is skipped, so rerunning the job after a partial
   failure publishes only what is missing.

Publishing uses npm trusted publishing: the job has `permissions: id-token: write`, npm (11.5.1 or
newer, which the job checks) exchanges the GitHub OIDC token for a short-lived publish token, and
provenance is attached. There is no `NPM_TOKEN` secret.

The npm packages are published while the GitHub release is still a draft; they do not download
anything from the release.

## One-time setup (repository owner)

npm trusted publishing can only be configured on a package that already exists on the registry:
npm has no "pending publisher" for a new name, so each package needs one first publish by hand. A
new trusted publisher must also complete a successful publish within 2 days, or it expires and has
to be deleted and created again. Sources: [npm: trusted publishers](https://docs.npmjs.com/trusted-publishers),
[`npm trust`](https://docs.npmjs.com/cli/v11/commands/npm-trust).

1. Sign in to npmjs.com and create the organization `hernandor` (Add Organization, free plan for
   public packages). This gives the `@hernandor` scope. If your npm username is `hernandor`, the
   scope already exists and you can skip this step. `not3code` is unscoped and stays under your
   user account.
2. Publish each of the six packages once by hand, with a placeholder version, from a scratch
   directory (`npm login` first):

   ```sh
   for name in not3code @hernandor/not3-darwin-arm64 @hernandor/not3-darwin-x64 \
               @hernandor/not3-linux-x64 @hernandor/not3-linux-arm64 @hernandor/not3-win32-x64; do
     dir=$(mktemp -d)
     cat > "$dir/package.json" <<JSON
   {"name": "$name", "version": "0.0.0", "description": "Placeholder. Install not3code.",
    "license": "MIT", "repository": {"type": "git", "url": "git+https://github.com/HernandoR/not3-rs.git"}}
   JSON
     (cd "$dir" && npm publish --access public)
   done
   ```

   `0.0.0` is the `latest` tag until the first real release replaces it. Do not publish a real
   version by hand: the workflow skips versions that already exist, and a hand-published version
   has no provenance.

3. For each of the six packages, open npmjs.com → the package → Settings → Trusted Publisher →
   GitHub Actions, and enter:
   - Organization or user: `HernandoR`
   - Repository: `not3-rs`
   - Workflow filename: `release.yml`
   - Environment: leave empty (the `publish-npm` job uses none)
4. Optionally, on the same page, set Publishing access to "Require two-factor authentication and
   disallow tokens", so only the workflow can publish.
5. Push the next `v*` tag within 2 days of step 3. Its `publish-npm` job is the first trusted
   publish; check that it succeeded and that `npx not3code --help` works.

## Troubleshooting

- **`npm publish` fails with 404 or "not authorized"**: the package has no trusted publisher for
  this repository and workflow, the publisher expired (no publish within 2 days), or the package
  does not exist yet. Redo step 2 or 3 for that package, then rerun `publish-npm`.
- **`not3code` says it cannot find `@hernandor/not3-…`**: the install omitted optional
  dependencies (`--omit=optional`, `--no-optional`), or a platform package failed to publish for
  that version. Rerun `publish-npm`; it skips what is already there.
