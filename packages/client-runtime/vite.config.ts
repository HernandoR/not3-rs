import "vite-plus/test/config";
import { defineConfig } from "vite-plus";

export default defineConfig({
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
    // The same ceilings as the root config. vitest's 5 s default fails CPU-heavy tests when CI
    // runs several packages' tests at once on a shared runner.
    hookTimeout: 60_000,
    testTimeout: 60_000,
    setupFiles: [
      "../shared/src/testing/longTempDir.ts",
      "../shared/src/testing/providerEnv.ts",
      "../shared/src/testing/gitEnv.ts",
    ],
  },
});
