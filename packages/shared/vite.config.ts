import { defineConfig } from "vite-plus";

// A task, not a package.json script, so it can list its cache inputs: automatic tracking
// (fspy, preloaded into child processes) panics in a process whose working directory was
// deleted, which shell.test.ts does on purpose. An explicit input list turns fspy off.
export default defineConfig({
  run: {
    tasks: {
      test: {
        command: "vp test run --config ../../vite.config.ts --dir .",
        cache: {
          // Everything the tests can read: this package, the workspace packages it imports (only
          // contracts, which imports none), shared configs, and the lockfile and patches.
          input: [
            "src/**",
            "package.json",
            "tsconfig.json",
            "vite.config.ts",
            { pattern: "packages/contracts/src/**", base: "workspace" },
            { pattern: "packages/contracts/package.json", base: "workspace" },
            { pattern: "packages/contracts/tsconfig.json", base: "workspace" },
            { pattern: "vite.config.ts", base: "workspace" },
            { pattern: "tsconfig*.json", base: "workspace" },
            { pattern: "package.json", base: "workspace" },
            { pattern: "pnpm-lock.yaml", base: "workspace" },
            { pattern: "pnpm-workspace.yaml", base: "workspace" },
            { pattern: "patches/**", base: "workspace" },
          ],
          output: [],
        },
      },
    },
  },
});
