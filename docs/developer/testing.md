# Testing

Testing patterns for Rust and TypeScript, with focus on Tauri-specific mocking.

## Running Tests

```bash
pnpm run check:all      # All tests and checks
pnpm run test           # Every package's TypeScript tests, then scripts/lib (single run)
pnpm run test:packages  # The same without apps/web
pnpm run test:web       # apps/web unit tests; extra args pass through (--shard=1/2)
pnpm run rust:test      # Rust tests
```

### Test Cache

`test`, `test:packages` and `test:web` run each package's `test` script through
`vp run --cache`. Vite Task records every file the test process reads (the package's
source, the workspace packages it imports, `vite.config.ts`, tsconfigs, `package.json`
files, `node_modules`) and the command line. When none of them changed since the last
passing run, it replays that run's output instead of running the tests:

```
~/packages/contracts$ vp test run --config ../../vite.config.ts --dir . ◉ cache hit, replaying
```

- `vp run --cache -vv --filter <pkg> test` lists the inputs of a cached run;
  `--dry-run` shows what would hit without running anything.
- Tasks run in a clean environment. Only Vite Task's fixed pass-through list (`PATH`,
  `HOME`, `CI`, ...) reaches a test, so a test that needs another variable gets it
  through its own setup, not from your shell.
- `packages/shared` defines `test` as a task in its own `vite.config.ts` with an explicit
  input list. The file tracer behind automatic tracking crashes in a process whose working
  directory was deleted, which one of its shell tests does on purpose. If shared starts
  importing another workspace package, add that package to the list.
- Failing runs are never cached. To force a rerun, use `vp run --no-cache ...` or
  `vp cache clean` (deletes `node_modules/.vite/task-cache`).
- CI keeps the same directory in the GitHub Actions cache (`.github/workflows/ci.yml`), so a
  push reruns only the packages whose inputs changed.

### CI Job Selection

Before any other job, CI's `changes` job runs `scripts/ci-changes.ts` on the pull request's
changed files and skips the jobs they cannot affect. A file inside a workspace package marks
that package and every package that depends on it, following the `workspace:` entries of the
`package.json` files (like grimp's import graph for Python). So:

- `apps/web/` alone: typecheck, lint and the web tests; no package tests, no Rust.
- `src-tauri/` alone: only the `rust` job.
- `packages/tauri-bridge/` or a package it depends on (`contracts`, `shared`): everything.
- `docs/` or top-level Markdown alone: nothing.

The lockfile, `package.json`, `vite.config.ts`, the shared tsconfigs, `ci.yml`, the script
itself and any path it does not know run every job, and so does every push to main. When you
add a top-level file or directory that only some jobs read, add it to `ONLY` in the script
(and a case to `scripts/ci-changes.test.ts`). To preview a branch:

```bash
git diff --name-only origin/main... | node scripts/ci-changes.ts --files
```

## TypeScript Testing

Uses **Vitest** + **@testing-library/react**. Configuration in `vitest.config.ts`.

### Test File Location

Place tests next to the code they test:

```
src/components/ui/Button.tsx
src/components/ui/Button.test.tsx
```

### Mocking Tauri APIs (Critical)

Tauri commands must be mocked since tests run outside the Tauri environment. Mocks are configured in `src/test/setup.ts`:

```typescript
// src/test/setup.ts
import { vi } from 'vitest'

// Mock Tauri event APIs
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}))

vi.mock('@tauri-apps/plugin-updater', () => ({
  check: vi.fn().mockResolvedValue(null),
}))

// Mock typed Tauri bindings (tauri-specta generated)
vi.mock('@/lib/tauri-bindings', () => ({
  commands: {
    greet: vi.fn().mockResolvedValue('Hello, test!'),
    loadPreferences: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: { theme: 'system' } }),
    savePreferences: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    sendNativeNotification: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: null }),
    saveEmergencyData: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    loadEmergencyData: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
    cleanupOldRecoveryFiles: vi
      .fn()
      .mockResolvedValue({ status: 'ok', data: 0 }),
  },
}))
```

### Testing with Mocked Commands

```typescript
import { vi } from 'vitest'
import { commands } from '@/lib/tauri-bindings'

const mockCommands = vi.mocked(commands)

test('loads preferences', async () => {
  mockCommands.loadPreferences.mockResolvedValue({
    status: 'ok',
    data: { theme: 'dark' },
  })

  // Test code that calls loadPreferences
})
```

### Test Wrapper for Providers

Components using TanStack Query need a provider wrapper:

```typescript
// src/test/utils.ts
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ReactNode } from 'react'

export function createTestQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  })
}

export function TestProviders({ children }: { children: ReactNode }) {
  const queryClient = createTestQueryClient()
  return (
    <QueryClientProvider client={queryClient}>
      {children}
    </QueryClientProvider>
  )
}
```

Usage:

```typescript
import { render } from '@testing-library/react'
import { TestProviders } from '@/test/utils'

test('component with query', () => {
  render(
    <TestProviders>
      <MyComponent />
    </TestProviders>
  )
})
```

### Testing Zustand Stores

```typescript
import { renderHook, act } from '@testing-library/react'
import { useUIStore } from '@/store/ui-store'

test('toggles sidebar visibility', () => {
  const { result } = renderHook(() => useUIStore())

  expect(result.current.leftSidebarVisible).toBe(true)

  act(() => {
    result.current.setLeftSidebarVisible(false)
  })

  expect(result.current.leftSidebarVisible).toBe(false)
})
```

## Rust Testing

### Unit Tests

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preferences_default() {
        let prefs = AppPreferences::default();
        assert_eq!(prefs.theme, "system");
    }
}
```

### Async Tests

```rust
#[tokio::test]
async fn test_async_operation() {
    let result = some_async_fn().await;
    assert!(result.is_ok());
}
```

### File Operation Tests

Use `tempfile` for tests that need file system access:

```rust
use tempfile::TempDir;

#[test]
fn test_file_operations() {
    let temp_dir = TempDir::new().unwrap();
    let file_path = temp_dir.path().join("test.json");

    // Test write
    std::fs::write(&file_path, "{}").unwrap();

    // Test read
    let content = std::fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "{}");
}
```

## Adding New Command Mocks

When adding new Tauri commands, update `src/test/setup.ts`:

```typescript
vi.mock('@/lib/tauri-bindings', () => ({
  commands: {
    // ... existing mocks
    myNewCommand: vi.fn().mockResolvedValue({ status: 'ok', data: null }),
  },
}))
```

## Best Practices

| Do                                    | Don't                         |
| ------------------------------------- | ----------------------------- |
| Mock Tauri commands in setup.ts       | Call real Tauri APIs in tests |
| Use `vi.mocked()` for type-safe mocks | Use untyped mock assertions   |
| Test user-visible behavior            | Test implementation details   |
| Use `tempfile` for Rust file tests    | Write to real file system     |
