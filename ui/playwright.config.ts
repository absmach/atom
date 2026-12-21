import { defineConfig, devices } from "playwright/test";

/**
 * The console as an Atom serves it: `proton run` prints the address of one on
 * a development database, whose administrator these tests sign in as.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  timeout: 30_000,
  use: {
    baseURL: `${(process.env.ATOM_CONSOLE_URL ?? "http://127.0.0.1:8080/console").replace(/\/$/, "")}/`,
    // An installed browser, such as "chrome", in place of Playwright's own.
    channel: process.env.PLAYWRIGHT_CHANNEL,
    trace: "on-first-retry",
  },
  projects: [
    { name: "desktop", use: { ...devices["Desktop Chrome"] } },
    { name: "mobile", use: { ...devices["Pixel 7"] } },
  ],
});
