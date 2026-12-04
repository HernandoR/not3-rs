import 'vite-plus/test/config'
import { defineConfig } from 'vite-plus'

// One IIFE that the shell embeds in the main window's initialization script.
export default defineConfig({
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    minify: true,
    lib: {
      entry: 'src/index.ts',
      formats: ['iife'],
      name: '__not3TauriBridge',
      fileName: () => 'bridge.iife.js',
    },
  },
  test: {
    environment: 'jsdom',
    include: ['src/**/*.test.ts'],
  },
})
