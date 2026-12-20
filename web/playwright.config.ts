import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests",
  timeout: process.env.CI ? 120000 : 60000,
  use: {
    channel: process.env.MUSTER_BROWSER,
    screenshot: "only-on-failure",
    viewport: { width: 1380, height: 860 },
  },
});
