import path from "node:path";
import type { NextConfig } from "next";

const workspace = path.join(import.meta.dirname, "..");

const nextConfig: NextConfig = {
  output: "standalone",
  outputFileTracingRoot: workspace,
  turbopack: { root: workspace },
  // The shared packages are TypeScript; there is no build of them.
  transpilePackages: ["@atom/ui", "@atom/database"],
  reactCompiler: true,
};

export default nextConfig;
