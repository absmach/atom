// The typed clients of examples/shop on a running Atom: what two programs, in
// TypeScript and in Go, get done with them, one after the other, and that
// nothing is changed or left out on the way (scripts/clients).
//
//   node scripts/clients.mjs [path of proton]
//
// Needs Docker and Go. Runs the image in ATOM_IMAGE, or the one of Proton's
// version. It works on a copy, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const proton = resolve(process.argv[2] ?? join(root, "proton/target/debug/proton"));

const project = mkdtempSync(join(tmpdir(), "clients-"));
cpSync(join(root, "examples/shop"), project, {
  recursive: true,
  filter: (from) => !from.endsWith(".proton"),
});
const edges = join(root, "scripts/clients/edges");
cpSync(`${edges}.ts`, join(project, "clients/typescript/edges.ts"));
cpSync(`${edges}.go`, join(project, "clients/go/edges/main.go"));
// A price may be beyond 2^53 here. Its column is the same.
const models = join(project, "schema/app.cedarschema");
const large = readFileSync(models, "utf8").replace("price: Long", '@type("bigint") price: Long');
assert(large.includes("bigint"));
writeFileSync(models, large);
// Ana is in more shops than a page holds.
const more = Array.from({ length: 120 }, (_, i) => 1000 + i);
writeFileSync(
  join(project, "seeds/0002_more.toml"),
  `[fixtures]
Shop = [${more.map((id) => `{ id = ${id}, name = "Shop ${id}" }`).join(", ")}]
Membership = [${more.map((id) => `{ id = ${id}, shop = ${id}, principal = "human:10", roles = ["admin"] }`).join(", ")}]
`,
);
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
  for (const [language, folder, program, main, edges] of [
    ["TypeScript", "typescript", process.execPath, ["main.ts"], ["edges.ts"]],
    ["Go", "go", "go", ["run", "."], ["run", "./edges"]],
  ]) {
    const run = (args) =>
      execFileSync(program, [...args, url], {
        cwd: join(project, "clients", folder),
        encoding: "utf8",
        stdio: ["ignore", "pipe", "inherit"],
      });
    const said = run(main);
    for (const line of [
      "renamed twice at once: Blue Mug, 300 ml",
      "reserved 2 of Blue Mug, 300 ml for 1800",
      "4 more: only 3 left",
      "50 more: at most 5 at a time",
      "Ben deletes it: 403",
    ]) {
      assert(said.includes(`${line}\n`), `${language}: "${line}" is not in\n${said}`);
    }
    assert.equal(run(edges), "nothing changed, nothing left out\n");
    console.log(`ok   ${language}`);
  }
} finally {
  app.kill("SIGTERM");
  await ended;
  rmSync(project, { recursive: true, force: true });
}
