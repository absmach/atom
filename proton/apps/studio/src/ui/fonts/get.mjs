// Makes the samples of the fonts in proton-engine's looks/fonts.json: for each,
// a file with only the letters its card shows, their styles, and who owns them.
// Run it again when that list or the words change: node get.mjs
import { readFileSync, writeFileSync } from "node:fs";

const here = (name) => new URL(name, import.meta.url);
/** What a card shows: its samples have these letters alone. */
const WORDS = JSON.parse(readFileSync(here("words.json"), "utf8"));
const fonts = JSON.parse(
  readFileSync(
    here("../../../../../crates/proton-engine/src/ui/looks/fonts.json"),
    "utf8",
  ),
);
const get = async (url) => {
  // Google sends woff2 only to a browser that reads it.
  const agent = "Mozilla/5.0 (X11; Linux x86_64) Chrome/130.0.0.0";
  const r = await fetch(url, { headers: { "User-Agent": agent } });
  return r.ok ? r : null;
};
/** A font's file with the letters of `text`, semibold where there is one. */
async function sample(family, weights, text) {
  for (const weight of weights) {
    const name = encodeURIComponent(family);
    const css = await get(
      `https://fonts.googleapis.com/css2?family=${name}:wght@${weight}&text=${encodeURIComponent(text)}`,
    );
    const url = css && /url\((\S+?)\)/.exec(await css.text())?.[1];
    if (url) return Buffer.from(await (await get(url)).arrayBuffer());
  }
  throw new Error(`no font ${family}`);
}
async function owner(family) {
  const folder = family.toLowerCase().replaceAll(" ", "");
  for (const [license, says] of [
    ["ofl", "SIL Open Font License 1.1"],
    ["apache", "Apache License 2.0"],
  ]) {
    const r = await get(
      `https://raw.githubusercontent.com/google/fonts/main/${license}/${folder}/METADATA.pb`,
    );
    const by = r && /copyright: "(.*)"/.exec(await r.text())?.[1];
    if (by) return `- ${family}: ${by} (${says})`;
  }
  throw new Error(`whose is ${family}?`);
}

const faces = [];
for (const [part, weights] of [
  ["heading", [600, 700, 400]],
  ["body", [400]],
])
  for (const family of new Set(fonts.map((f) => f[part]))) {
    const file = `${part}-${family.toLowerCase().replaceAll(" ", "-")}.woff2`;
    writeFileSync(here(file), await sample(family, weights, WORDS[part]));
    faces.push(
      `@font-face {\n  font-family: "${part} ${family}";\n  src: url("./${file}") format("woff2");\n}\n`,
    );
  }
writeFileSync(here("fonts.css"), `/* Made by get.mjs. */\n${faces.join("")}`);
const all = new Set(fonts.flatMap((f) => [f.heading, f.body]));
const owners = await Promise.all([...all].sort().map(owner));
writeFileSync(
  here("LICENSES.md"),
  `# The fonts sampled here\n\nEach file has only the letters its card shows, as Google Fonts serves them.\nMade by get.mjs.\n\n${owners.join("\n")}\n`,
);
