/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Tauri expects a fixed dev port and no screen clearing (keeps Rust errors visible).
export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  resolve: {
    alias: { '@edition': '/src/edition/free.ts' },
    // Tests that mount a component need Svelte's browser build, not the server one.
    ...(mode === 'test' ? { conditions: ['browser'] } : {}),
  },
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    // the browser-only mock reads ../catalog/models.json
    fs: { allow: ['..'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    target: 'es2022',
    sourcemap: false,
    // index.html = desktop app, mobile.html = Android client (apps/mobile, M5)
    rollupOptions: {
      input: { main: 'index.html', mobile: 'mobile.html' },
    },
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
}));
