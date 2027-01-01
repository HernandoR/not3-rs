# App User Guide

## Getting Started

Welcome! This guide covers the core features available in the app.

## Keyboard Shortcuts

### Global Shortcuts

| Shortcut        | Mac          | Windows/Linux | Action                |
| --------------- | ------------ | ------------- | --------------------- |
| Command Palette | Cmd+K        | Ctrl+K        | Open command palette  |
| Preferences     | Cmd+,        | Ctrl+,        | Open preferences      |
| Quick Pane      | Configurable | Configurable  | Open quick entry pane |
| Left Sidebar    | Cmd+1        | Ctrl+1        | Toggle left sidebar   |
| Right Sidebar   | Cmd+2        | Ctrl+2        | Toggle right sidebar  |

## Core Features

### Command Palette

Press **Cmd+K** to open the command palette - a quick way to find and run any action. Start typing to search through available commands.

### Scheduled tasks

1. Open **Settings → Scheduled tasks → New task**. Choose the computer and project that should run the prompt.
2. Give the task a title, enter the prompt and choose a model. Select a one-time run, a time on selected weekdays, or an interval. Fixed times follow the time zone on the computer running Ferrum.
3. For an existing thread, choose **Queue** to wait for the current turn. When the server offers **Steer or start**, it can send the prompt to an active turn that accepts input.
4. Select **Create task**. Keep Ferrum running on that computer. **Run now** sends a real request and can use provider credits. To pause future runs, turn off **Enabled** and save the task.

### Upgrading an existing computer

The desktop app checks the database when it starts. A supported older database is
backed up and upgraded automatically. Leave the app running until the upgrade finishes.
For a managed SSH or WSL computer the backup stays on that computer. If you used
a separate database folder, keep it connected and use the same folder during the
upgrade. On SSH and WSL, check **Database folder** before reconnecting.

Keep the backup if you might need to return to the earlier app. The older app cannot
read an upgraded database. If the migration history is unexpected, the app stops
without upgrading it. Keep the database and its backups together. The startup screen
offers a feedback draft that leaves out the file paths.

### Send feedback

Open **Help → Feedback** or **Settings → About → Feedback**. Expand **Preview issue body** to see exactly what the link will send. The optional session log contains UTC times, severity levels and event categories. Clear **Include session log** to leave it out.

On iPhone and iPad, tap **Feedback** on the pairing screen or beside **Threads**. You can report a pairing problem even before you connect. The optional mobile log records pairing, connection and Keychain events. Disconnecting clears it.

Choose **Open issue draft on GitHub**. GitHub receives the draft in the URL and your browser can save it in history. Describe the steps that caused the problem, remove any private information and submit the issue yourself. Closing the tab without submitting leaves the issue unfiled.

If the local server cannot start, expand **Feedback** under the error message. Database backup paths stay on the screen and are excluded from the draft. If the app itself fails to load, expand **More options** on the startup error screen instead. **Copy error details** is separate and can include local paths. If you cannot reach the error screen, use the [feedback template](../../README.md#feedback).

### Quick Pane

The Quick Pane is a small floating window that can be summoned with a global keyboard shortcut, even when the app is in the background. Use it for quick data entry or actions without switching to the main window.

Configure the Quick Pane shortcut in **Preferences → Keyboard Shortcuts**.

### Preferences

Press **Cmd+,** to open preferences:

- **Theme**: Light, Dark, or System
- **Language**: Select your preferred language
- **Keyboard Shortcuts**: Customize the Quick Pane shortcut

### Native Menus

Access features from the menu bar:

- **App Menu**: About, Check for Updates, Preferences, Quit
- **View Menu**: Toggle sidebars

Search the command palette for **Feedback** to open the same preview.

## Layout

- **Title Bar**: Window controls and app title
- **Left Sidebar**: Collapsible panel (Cmd+1)
- **Main Content**: Primary app content
- **Right Sidebar**: Collapsible panel (Cmd+2)

## Updating an existing Ferrum home

The first launch with the 0.1.18 server backs up a recognized older database before upgrading it. Allow the process to finish. Keep the copy in `userdata/backups` if you may need to go back to an earlier build. A backup on a managed SSH or WSL machine stays there.

If the app reports an unknown database version or a missing external database, keep the original files in place. Check the computer and **Database folder** before retrying. See the [migration and recovery notes](../developer/releases.md#migrating-a-home-to-the-pinned-migration) for details.

## Updates

The app checks for updates automatically:

- Manual check: App menu → Check for Updates
- Updates download from GitHub releases
- You'll be notified when updates are available

---

_This user guide should be expanded as new features are added to the app._
