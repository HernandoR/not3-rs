# M0 gap list

Gaps between the copied UI and Ferrum found by running the core flows in a browser, with no Tauri shell.

## How to run

1. Make sure the Ferrum binary exists: `pnpm run ferrum:build`.
2. Run `node scripts/m0/run-m0.ts`. It builds `apps/web`, generates a random owner secret and prints the Ferrum command and the secret. Use `--print-only` to skip the build, and `--base-dir <dir>` to reuse a scratch home.
3. Run the printed command in a separate terminal. It has this form:
   `T3CODE_BOOTSTRAP_CREDENTIAL=<secret> <ferrum> --static-dir apps/web/dist --base-dir <scratch home> --mode web`
4. Open the URL Ferrum serves (port 3773 unless taken), and enter the secret on the pairing screen.
5. Work through `scripts/m0/core-flows.md` and fill in its result column.
6. Add one row below for every failing flow.

Run it again after each Ferrum bump to check the supported server range.

## Gaps

Owner is `UI` or `Ferrum`. Decision is `fix`, `accept` or `report-upstream`.

| Flow | Symptom | Owner | Decision |
| --- | --- | --- | --- |
|  |  |  |  |
