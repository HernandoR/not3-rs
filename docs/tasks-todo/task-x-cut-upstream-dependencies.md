# Cut reliance on the upstream projects

Remove, or replace with owner-controlled values, every link to and reliance on T3 Code
(`pingdotgg/t3code`, `t3.codes`) and upstream Ferrum (`ttulttul/Ferrum`) that could be blocked
or poisoned later. The full inventory, with locations and a recommended action per item, is
`docs/developer/upstream-dependencies.md`.

## Order

1. Critical, live: C1 pairing links through `app.t3.codes`, C2 the `app.t3.codes`/`t3code-dev:`
   sign-in handoff, C3 the Ferrum triage playbook that fetches and follows upstream
   instructions, C4 `npx t3 triage`, C5 Ferrum's hourly model manifest from upstream `main`,
   C7 the upstream mobile-app row.
2. Critical, dormant: C6 `curl t3.codes/install.sh | sh`, C8 the upstream GitHub App prompt.
3. High: H1 thread links, H2 upstream link handling, H3 Ferrum's npm `t3` update-track check.
4. Medium and Low: supply chain (vendored `pierre-words`, Ferrum fork CI cloning upstream),
   then user-facing links.
5. Detach `HernandoR/not3code` and `HernandoR/Ferrum` from GitHub's fork network.

Changes land in three places: this repo (shell and copied UI), the fork `HernandoR/not3code`
(keep the copied UI in step), and the Ferrum fork (C3, C5, H3). Update the tests that pin
upstream values alongside each fix.
