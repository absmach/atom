// The guide's pictures, taken of Studio itself: the booking example with the
// seeds and the small UI in `shots/`, running, with a number on each part the
// guide's text speaks of. Run it again when what they show changes.
//
//   node e2e/shots.mjs <atom> <chromium> [name...]
//
// <atom> is the `atom` program beside its `proton-server`; the pages are
// Studio's `dist`, built first. It needs Docker, takes about two minutes, and
// writes docs/public/shots/<name>.webp: all of them, or those named.

import { spawn, spawnSync } from "node:child_process";
import {
  chmodSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { LOOK, shot } from "./shots/shot.mjs";
import { changing, newApp, reading, run } from "./shots/tour.mjs";

const [cli, executablePath, ...only] = process.argv.slice(2);
if (!cli || !executablePath) {
  console.error("usage: node e2e/shots.mjs <atom> <chromium> [name...]");
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../../..");
const out = join(root, "docs/public/shots");
mkdirSync(out, { recursive: true });

const scratch = mkdtempSync(join(tmpdir(), "studio-shots-"));
const booking = join(scratch, "booking");
cpSync(join(root, "examples/proton-app"), booking, { recursive: true });
for (const part of ["seeds", "ui"])
  cpSync(join(here, "shots", part), join(booking, part), { recursive: true });

// A stand-in for the agent, which answers the wizard's questions.
const agents = join(scratch, "bin");
mkdirSync(agents);
cpSync(join(here, "shots/agent.sh"), join(agents, "claude"));
chmodSync(join(agents, "claude"), 0o755);
const env = {
  ...process.env,
  HOME: join(scratch, "home"),
  ATOM_UPDATE_CHECK: "off",
  PATH: `${agents}:${process.env.PATH}`,
  ATOM_STUDIO_DIR: resolve(here, "../dist"),
};
mkdirSync(env.HOME);

/** `atom serve` on a folder, and the address it prints. */
function serve(cwd) {
  return new Promise((ok, fail) => {
    const p = spawn(resolve(cli), ["serve", "."], { cwd, env });
    let said = "";
    const take = (d) => {
      said += d;
      const url = /http:\/\/\S+#token=\S+/.exec(said)?.[0];
      if (url) ok({ p, url });
    };
    p.stdout.on("data", take);
    p.stderr.on("data", take);
    p.on("exit", (code) => fail(new Error(`atom serve: ${code} ${said}`)));
  });
}

async function stop({ p }) {
  p.removeAllListeners("exit");
  const ended = new Promise((r) => p.on("exit", r));
  p.kill("SIGTERM");
  await ended;
}

const browser = await chromium.launch({ executablePath });
const context = await browser.newContext(LOOK);
const missed = [];

/** Takes the pictures of one chapter, in a page of its own. */
async function chapter({ url }, dir, [name, take]) {
  const page = await context.newPage();
  try {
    await page.goto(url);
    await take({
      page,
      shot: async (name, parts) => {
        if (!only.length || only.includes(name))
          await shot(page, out, name, parts);
      },
      read: (file) => readFileSync(join(dir, file), "utf8"),
      write: (file, text) => writeFileSync(join(dir, file), text),
    });
  } catch (e) {
    missed.push(name);
    console.log(`FAILED: ${name}: ${e.message}`);
  }
  await page.close();
}

const library = join(scratch, "library");
mkdirSync(library);
const running = [];
try {
  running.push(await serve(booking), await serve(library));
  const [app, empty] = running;
  await Promise.all([
    chapter(empty, library, ["new app", newApp]),
    chapter(app, booking, ["run", run]),
  ]);
  await Promise.all(
    Object.entries(reading).map((c) => chapter(app, booking, c)),
  );
  // These change the project's files, so they go one by one.
  for (const c of Object.entries(changing)) await chapter(app, booking, c);
} catch (e) {
  missed.push("the rest");
  console.log(`FAILED: ${e.stack}`);
} finally {
  await browser.close();
  for (const s of running) await stop(s);
  // The database outlives Studio, so that the next start is quick.
  const { stdout } = spawnSync(
    "docker",
    ["compose", "ls", "-a", "--format", "json"],
    { encoding: "utf8" },
  );
  for (const { Name, ConfigFiles } of JSON.parse(stdout || "[]"))
    if (ConfigFiles.startsWith(scratch))
      spawnSync("docker", ["compose", "-p", Name, "down", "-v"]);
  rmSync(scratch, { recursive: true, force: true });
}
process.exit(missed.length ? 1 : 0);
