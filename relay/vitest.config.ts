import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      miniflare: {
        bindings: { AUTH_TIMEOUT_MS: "800", SESSION_TIMEOUT_MS: "1000" },
      },
    }),
  ],
  test: {
    testTimeout: 20_000,
  },
});
