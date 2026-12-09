import { defineConfig, devices } from "@playwright/test";

const port = Number(process.env.TP_E2E_PORT || "14321");
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 30_000,
  reporter: process.env.CI ? "line" : "list",
  use: {
    baseURL,
    trace: "on-first-retry",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    command: "python3 e2e/fixture_server.py",
    url: `${baseURL}/api/lan/me`,
    reuseExistingServer: false,
    timeout: 20_000,
    env: {
      TP_E2E_PORT: String(port),
    },
  },
});
