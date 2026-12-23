import { readdirSync, readFileSync } from "node:fs";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** Proton's version, which the server that serves these pages checks. */
function version(): Plugin {
  const cargo = readFileSync(
    new URL("../../Cargo.toml", import.meta.url),
    "utf8",
  );
  const said = /\[workspace\.package\][^[]*?\nversion = "([^"]+)"/.exec(cargo);
  if (!said) throw new Error("proton/Cargo.toml names no workspace version");
  return {
    name: "proton-version",
    transformIndexHtml: (html) =>
      html.replace(
        "<head>",
        `<head>\n    <meta name="proton-version" content="${said[1]}" />`,
      ),
  };
}

/** The guide's pictures, which the documentation site shows too: Studio's own
 * copy, so that the guide needs no network. */
function shots(): Plugin {
  const from = new URL("../../../docs/public/shots/", import.meta.url);
  return {
    name: "guide-shots",
    generateBundle() {
      for (const name of readdirSync(from))
        this.emitFile({
          type: "asset",
          fileName: `shots/${name}`,
          source: readFileSync(new URL(name, from)),
        });
    },
  };
}

// `proton serve` and the desktop app serve what this builds. There is no
// proxy for development: the server answers only pages it served itself, so
// build with `--watch` and reload.
export default defineConfig({
  plugins: [react(), tailwindcss(), version(), shots()],
  build: {
    // A font is fetched when it is shown, not carried in the styles.
    assetsInlineLimit: (file) => (file.endsWith(".woff2") ? false : undefined),
  },
});
