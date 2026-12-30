import { defineConfig } from '@playwright/test';

// UI tests (M6, ADR 0031): the real UI in Chromium against the browser-only mock
// backend (`npm run dev:ui`). Browsers: `npx playwright install chromium`; set
// PLAYWRIGHT_BROWSERS_PATH to keep them off the system drive.
// E2E_PORT runs the UI on another port when :5173 is taken (another checkout).
const port = process.env.E2E_PORT ?? '5173';

export default defineConfig({
  testDir: '.',
  fullyParallel: true,
  retries: process.env.CI ? 1 : 0,
  reporter: [['list']],
  use: {
    baseURL: `http://localhost:${port}`,
    locale: 'pl-PL',
    colorScheme: 'dark',
    trace: 'retain-on-failure',
  },
  webServer: {
    command: `npm run dev -w @lokalsi/ui -- --port ${port} --strictPort`,
    url: `http://localhost:${port}`,
    reuseExistingServer: true,
    timeout: 60_000,
  },
});
