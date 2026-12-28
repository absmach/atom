// The typed clients of examples/shop on a running Atom: what two programs, in
// TypeScript and in Go, get done with them, one after the other.
//
//   node scripts/clients.mjs [path of proton]
//
// Needs Docker and Go. Runs the image in ATOM_IMAGE, or the one of Proton's
// version. It works on a copy, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const proton = resolve(process.argv[2] ?? join(root, "proton/target/debug/proton"));

const project = mkdtempSync(join(tmpdir(), "clients-"));
cpSync(join(root, "examples/shop"), project, {
  recursive: true,
  filter: (from) => !from.endsWith(".proton"),
});
const app = spawn(proton, ["run", project], { stdio: ["ignore", "pipe", "inherit"] });
const ended = new Promise((done) => app.once("exit", done));

/** Where Atom answers, once it does. */
const address = () =>
  new Promise((found, failed) => {
    let said = "";
    const late = setTimeout(() => failed(new Error(`Atom did not start:\n${said}`)), 120_000);
    app.stdout.on("data", (some) => {
      said += some;
      const at = /running\S* at (http:\S+)/.exec(said);
      if (at) {
        clearTimeout(late);
        found(at[1]);
      }
    });
    ended.then(() => failed(new Error(`proton run ended:\n${said}`)));
  });

try {
  const url = await address();
  for (const [language, folder, program, args] of [
    ["TypeScript", "typescript", process.execPath, ["main.ts"]],
    ["Go", "go", "go", ["run", "."]],
  ]) {
    const said = execFileSync(program, [...args, url], {
      cwd: join(project, "clients", folder),
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    });
    for (const line of [
      "renamed twice at once: Blue Mug, 300 ml",
      "reserved 2 of Blue Mug, 300 ml for 1800",
      "50 more: only 3 left",
      "Ben deletes it: 403",
    ]) {
      assert(said.includes(`${line}\n`), `${language}: "${line}" is not in\n${said}`);
    }
    console.log(`ok   ${language}`);
  }
} finally {
  app.kill("SIGTERM");
  await ended;
  rmSync(project, { recursive: true, force: true });
}
