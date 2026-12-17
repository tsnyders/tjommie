import type { NextConfig } from "next";

// A static export that the desktop app serves from app://tjommie. trailingSlash gives every page its own
// folder with an index.html, so the app protocol maps paths without guessing. The workspace packages ship
// TypeScript source, so Next compiles them.
const nextConfig: NextConfig = {
  output: "export",
  trailingSlash: true,
  transpilePackages: ["@tjommie/protocol", "@tjommie/client", "@tjommie/mobile", "@tjommie/transport"],
  devIndicators: false,
  // The Android packaging (packages/mobile/scripts/package.ts) sets TJOMMIE_UI_SOURCE_MAPS=1: a source map beside every chunk, naming the
  // files on disk the chunk was made from (input maps off, or a package's own sources would stand in for them), is how its third-party
  // notices know which npm packages the app contains. It deletes the maps before the APK is made.
  ...(process.env.TJOMMIE_UI_SOURCE_MAPS === "1" ? { productionBrowserSourceMaps: true, experimental: { turbopackInputSourceMaps: false } } : {}),
};

export default nextConfig;
