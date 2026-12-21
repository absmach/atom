import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  test: {
    environment: "jsdom",
    setupFiles: ["./packages/testing/setup.ts"],
    include: [
      "ui/**/*.test.{ts,tsx}",
      "packages/**/*.test.{ts,tsx}",
      "proton/apps/studio/**/*.test.{ts,tsx}",
    ],
  },
  resolve: {
    alias: { "@": new URL("./ui", import.meta.url).pathname },
  },
});
