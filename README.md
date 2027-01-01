# Tauri React Template

A "batteries-included" template for building production-ready desktop applications with **Tauri v2**, **React**, and **TypeScript**. Designed with opinionated patterns that help both human developers and AI coding agents build well-architected apps from the start.

## Download

Get the latest release of Not3 Code for your system:

| OS      | Architecture          | Download                                                                                                                                                                                                  |
| ------- | --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS   | Apple Silicon (arm64) | [Not3-Code_macos-arm64.dmg](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_macos-arm64.dmg)                                                                                      |
| macOS   | Intel (x64)           | [Not3-Code_macos-x64.dmg](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_macos-x64.dmg)                                                                                          |
| Windows | x64                   | [Not3-Code_windows-x64-setup.exe](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_windows-x64-setup.exe)                                                                          |
| Linux   | x64                   | [AppImage](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_linux-x64.AppImage) · [deb](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_linux-x64.deb)     |
| Linux   | arm64                 | [AppImage](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_linux-arm64.AppImage) · [deb](https://github.com/HernandoR/not3-rs/releases/latest/download/Not3-Code_linux-arm64.deb) |

All releases are on the [Releases page](https://github.com/HernandoR/not3-rs/releases). Installed apps update themselves.

## Scheduled tasks

Open **Settings → Scheduled tasks**, choose a machine and a project, then schedule a prompt once, at a fixed local time or on an interval. Keep Ferrum running on that machine. Fixed times follow the server’s time zone.

For a busy thread, **Queue** waits for the current turn to finish. **Steer or start** sends the prompt to the running turn if it can accept input and queues it otherwise. See the [0.1.18 compatibility notes](docs/developer/t3-0.1.18.md) for the client changes and upgrade behavior.

## Feedback

Open **Help → Feedback** or **Settings → About → Feedback** in Not3 Code to preview a report with your app version, OS and recent diagnostic events. On iPhone or iPad, tap **Feedback** on the pairing screen or beside **Threads**. You can exclude the log before opening GitHub. Only you can submit the report.

If you cannot open the app, [open a prefilled GitHub issue draft](https://github.com/HernandoR/not3-rs/issues/new?body=%23%23%20What%20happened%3F%0A%0A%23%23%20Steps%20to%20reproduce%0A1.%20%0A%0A%23%23%20What%20did%20you%20expect%3F%0A%0A%23%23%20Environment%0A-%20Not3%20Code%20version%0A-%20OS%0A%0A%23%23%20Session%20log%20%28optional%29%0AOnly%20include%20diagnostic%20information%20you%20are%20comfortable%20sharing%20publicly.). This link includes the template only. Review the public report and submit it yourself on GitHub.

## Why This Template?

Most Tauri starters give you a blank canvas. This template gives you a **working application** with patterns already established:

- **Type-safe Rust-TypeScript bridge** via tauri-specta.
- **Performance patterns enforced by tooling** - all the usual linting plus ast-grep for common anti-patterns
- **Multi-window architecture** already working (quick pane with global shortcut as a demo)
- **Cross-platform ready** with platform-specific title bars, window controls, and native menu integration
- **i18n built-in** with RTL support

## Stack

| Layer    | Technologies                                    |
| -------- | ----------------------------------------------- |
| Frontend | React 19, TypeScript, Vite 7                    |
| UI       | shadcn/ui v4, Tailwind CSS v4, Lucide React     |
| State    | Zustand v5, TanStack Query v5                   |
| Backend  | Tauri v2, Rust                                  |
| Testing  | Vitest v4, Testing Library                      |
| Quality  | ESLint, Prettier, ast-grep, knip, jscpd, clippy |

## What's Already Built

The template includes a working application with these features implemented:

### Core Features

- **Command Palette** (`Cmd+K`) - Searchable command launcher with keyboard navigation
- **Quick Pane** - Global shortcut (`Cmd+Shift+.`) opens a floating window from any app, even fullscreen. Uses native NSPanel on macOS for proper fullscreen overlay behavior.
- **Keyboard Shortcuts** - Platform-aware shortcuts with automatic menu integration
- **Native Menus** - File, Edit, View menus built from JavaScript with full i18n support
- **Preferences System** - Settings dialog with Rust-side persistence, React hooks, and type-safe access throughout
- **Collapsible Sidebars** - Empty left and right sidebars with state persistence via resizable panels
- **Theme System** - Light/dark mode with system preference detection, synced across windows
- **Notifications** - Toast notifications for in-app feedback, plus native system notifications
- **Auto-updates** - Tauri updater plugin configured with GitHub Releases integration and update checking on launch
- **Logging** - Structured logging utilities for both Rust and TypeScript with consistent formatting
- **Crash Recovery** - Emergency data persistence for recovering unsaved work after unexpected exits

### Architecture Patterns

- **Three-layer state management** - Clear decision tree: `useState` (component) → `Zustand` (global UI) → `TanStack Query` (persistent data "not owned by the app)
- **Event-driven Rust-React bridge** - Menus, shortcuts, and command palette all route through the same command system
- **React Compiler** - Automatic memoization means no manual `useMemo`/`useCallback` needed

### Cross-Platform

| Platform | Title Bar            | Window Controls | Bundle Format |
| -------- | -------------------- | --------------- | ------------- |
| macOS    | Custom with vibrancy | Traffic lights  | `.dmg`        |
| Windows  | Custom               | Right side      | `.msi`        |
| Linux    | Native + toolbar     | Native          | `.AppImage`   |

Platform detection utilities, platform-specific UI strings ("Reveal in Finder" vs "Show in Explorer"), and separate Tauri configs per platform are all set up.

### Developer Experience

- **Type-safe Tauri commands** - tauri-specta generates TypeScript bindings from Rust, with full autocomplete and compile-time checking
- **Static analysis** - ESLint, Prettier, ast-grep (architecture enforcement), knip (unused code), jscpd (duplication)
- **Single quality gate** - `pnpm run check:all` runs TypeScript, ESLint, Prettier, ast-grep, clippy, and all tests
- **Testing patterns** - Vitest setup with Tauri command mocking

## Tauri Plugins Included

| Plugin            | Purpose                          |
| ----------------- | -------------------------------- |
| single-instance   | Prevent multiple app instances   |
| window-state      | Remember window position/size    |
| fs                | File system access               |
| dialog            | Native open/save dialogs         |
| notification      | System notifications             |
| clipboard-manager | Clipboard access                 |
| global-shortcut   | System-wide keyboard shortcuts   |
| updater           | In-app auto-updates              |
| opener            | Open URLs/files with default app |
| tauri-nspanel     | macOS floating panel behavior    |

## AI-Ready Development

This template is designed to work well with AI coding agents like Claude Code:

- **Comprehensive documentation** in `docs/developer/` covering all patterns. Human readable but really designed to explain the "why" of certain patterns to AI agents. Not slop.
- **Claude Code integration** - Custom commands (`/check`, `/cleanup`) and a couple of specialized agents
- **Sensible file organization** - React code in `src/` with clear separation (components, hooks, stores, services), Rust in `src-tauri/src/` with modular command organization. Predictable structure for both humans and AI.

## Getting Started

See **[Using This Template](docs/USING_THIS_TEMPLATE.md)** for setup instructions and workflow guidance.

### Quick Start

```bash
git clone <your-repo>
cd your-app

# Ubuntu: installs the Tauri system packages, the pinned Rust, Node.js and pnpm,
# then the JS dependencies. Needs `just` and sudo.
just setup

# Other platforms: install Rust, Node.js (package.json "engines") and pnpm yourself.
# See https://tauri.app/start/prerequisites/ for platform-specific deps.
pnpm install

pnpm run dev
```

## Documentation

- **[Developer Docs](docs/developer/)** - Architecture, patterns, and detailed guides
- **[User Guide](docs/userguide/)** - End-user documentation template
- **[Using This Template](docs/USING_THIS_TEMPLATE.md)** - Setup and workflow guide

## License

[MIT](LICENSE.md)

---

Built with [Tauri](https://tauri.app) | [shadcn/ui](https://ui.shadcn.com) | [React](https://react.dev)
