# Not3 Code for iPhone and iPad

The Expo app in `apps/mobile` is a selective port from [T3 Code v0.1.15](https://github.com/pingdotgg/t3code/tree/d6af543d8fe027daae8034d1edc6daa10ba3768b/apps/mobile).
The upstream MIT notice is in `apps/mobile/LICENSE.t3code`. The app shares the desktop
brand and uses the pinned Ferrum protocol. It has its own Expo configuration and
a small client for the operations below. No upstream Apple team, EAS project,
cloud login or hosted pairing service is configured.

## Connect

1. Keep the computer running Not3 Code open. In Connections, enable a specific
   LAN or Tailscale address. Loopback alone cannot be reached from a phone.
2. In Sharing & access, create a pairing link or code with suitable permissions.
3. Allow local network access on the phone. Paste the link into Pair computer,
   or enter the private IPv4 address, port and one-time code.
4. Open an existing thread. Check messages, send text, and allow once or decline
   supported pending requests. A wide iPad window displays the list alongside
   the selected thread. A narrow window uses a single pane.

Only literal RFC 1918 and 100.64.0.0/10 addresses are accepted. Prefer Tailscale.
Plain HTTP on an ordinary LAN transmits credentials and messages without encryption.
The client checks environment identity again before requesting a WebSocket ticket.
That check helps detect address reassignment but cannot authenticate a hostile host.
Pairing and ticket requests reject redirects. One session is stored in device-only
Keychain storage. Disconnect clears this local copy. Revoke access on the computer
to invalidate the credential there.

Ferrum owns the repository, agents, terminal and history. The client keeps drafts
in memory, subscribes to shell changes, and refreshes the current thread periodically.
Backgrounding closes the connection. Foregrounding reads fresh state. Check the
thread before retrying an interrupted action. Writes are never replayed automatically.

## Share feedback

Tap **Feedback** on the pairing screen or beside **Threads** to preview a GitHub
issue locally. Pairing is optional. The preview includes the app version from
`apps/mobile/app.json`, the mobile client and iOS. Turn off **Include session log**
to remove all events. The in-memory log holds up to 32 UTC times, levels and fixed
categories for pairing, connection changes and Keychain operations. Disconnecting
clears the log. The client excludes error text, addresses, codes, tokens, device
names and thread content.

**Open issue draft on GitHub** sends the displayed preview to
[`HernandoR/not3-rs/issues/new`](https://github.com/HernandoR/not3-rs/issues/new)
in the link, which may appear in browser history. The shared draft builder drops
the oldest complete events to keep the link within 1,900 characters. Edit the
report and choose whether to submit it on GitHub. The app never submits an issue.

## Build and test

From the workspace root, install with `pnpm install --frozen-lockfile`. Run:

```sh
pnpm --filter @t3tools/mobile run typecheck
pnpm --filter @t3tools/mobile run test
pnpm --filter @t3tools/mobile run bundle:ios
pnpm --filter @t3tools/mobile run prebuild:ios
```

The export produces a Hermes bundle. Prebuild creates an ignored Xcode project
for both device families. Use a Mac with Xcode first-launch components installed,
an iOS simulator runtime and CocoaPods. Run `pnpm --filter @t3tools/mobile run ios`
for a local Release build. Device builds need a signing team and a registered
bundle identifier. The default is `io.github.hernandor.not3code.mobile`.
Desktop tags do not publish this app.

For an integration test on Apple Silicon, run:

```sh
pnpm run ferrum:build
node apps/mobile/scripts/ferrum-smoke.mjs src-tauri/binaries/ferrum-aarch64-apple-darwin
```

The test creates a disposable Ferrum home, maps a fixture private address to
loopback, pairs, creates a fixture thread, sends a message and reads it back.
It uses Node transports and does not require a provider account. Both Ferrum
0.1.15 and 0.1.18 passed this check with orchestration protocol 2. The client
reads a fresh shell snapshot after reconnecting and never resumes an event
cursor from a previous connection.

### Feedback smoke test

Use a fresh simulator with local signing so iOS supplies the Keychain entitlements.
A build without those entitlements records a Keychain read error on first launch.

1. Open **Feedback** before pairing. Check that the preview shows the app version
   and iOS and that VoiceOver identifies **Open issue draft on GitHub** as a link.
   Close the sheet without following the link.
2. Enter a deliberately invalid pairing link such as `invalid-private-test-value`.
   Submit the pairing form and reopen **Feedback**. The log should show `ERROR pairing`.
   The input and error message must be absent.
3. Turn **Include session log** off. The entire log section should disappear.
   Turn it back on and check that the original event time is unchanged. Close
   the sheet and confirm the pairing form is available again.

## Before distributing a build

- Exercise real local network permission, HTTP and WebSocket behavior, including
  a rejected redirect, over LAN and Tailscale. Confirm Keychain restore and revocation.
- Verify iPhone keyboard behavior, iPad split screen and resizing, background
  reconnect, interrupted sends, and live accept and decline against a test agent.
- Check device signing, app icons and provisioning before TestFlight.

The initial client covers a single computer and recent messages in existing threads.
New project and thread creation, attachments, push notifications, widgets, offline
history, camera scanning and non-binary approval forms are outside this first port.
