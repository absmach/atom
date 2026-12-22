// What Studio's pages may weigh, as built in `dist`: the script a window
// loads first, and each part loaded later. Run after `vite build`.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const FIRST = 450 * 1024;
const PART = 500 * 1024;

const dist = join(dirname(fileURLToPath(import.meta.url)), "../dist");
const html = readFileSync(join(dist, "index.html"), "utf8");
const first = /<script type="module"[^>]*src="\/assets\/([^"]+\.js)"/.exec(
  html,
)?.[1];
if (!first) throw new Error("dist/index.html loads no script");
const kb = (n) => `${Math.round(n / 1024)} KB`;
let over = 0;
for (const name of readdirSync(join(dist, "assets")).filter((n) =>
  n.endsWith(".js"),
)) {
  const size = statSync(join(dist, "assets", name)).size;
  const most = name === first ? FIRST : PART;
  if (size > most) {
    over++;
    console.error(`${name} is ${kb(size)}, over ${kb(most)}`);
  }
}
const size = statSync(join(dist, "assets", first)).size;
console.log(`first script ${kb(size)} of ${kb(FIRST)}; ${over} over`);
process.exit(over ? 1 : 0);
