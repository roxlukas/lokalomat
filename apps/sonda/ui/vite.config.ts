/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Lokalomat Sonda (ADR 0056): its own small UI with the app UI's tokens,
// fonts and translation helpers.
export default defineConfig({
  plugins: [svelte()],
  resolve: {
    alias: {
      '@ui': '/../../../ui/src',
    },
  },
  clearScreen: false,
  server: {
    port: 5174,
    strictPort: true,
    fs: { allow: ['../../..'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: { target: 'es2022', sourcemap: false },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
  },
});
