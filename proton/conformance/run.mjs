// Compares Atom's explorer with Studio's on the example app and its database:
// starts both, asks both, and stops them.
//
//   node conformance/run.mjs [path of proton]
//
// Needs Docker. Runs the Atom image in ATOM_IMAGE.

import { spawn, spawnSync } from "node:child_process";
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "../..");
const proton = resolve(process.argv[2] ?? join(root, "proton/target/debug/proton"));
const project = mkdtempSync(join(tmpdir(), "conformance-"));
const left = [];

/** Starts `proton <command>`, and waits for the address it prints. */
function start(command, address) {
  const child = spawn(proton, [command, project], { stdio: ["ignore", "pipe", "inherit"] });
  left.push(child);
  return new Promise((found, failed) => {
    let said = "";
    const late = setTimeout(() => failed(new Error(`proton ${command}: ${said}`)), 180_000);
    child.on("exit", () => failed(new Error(`proton ${command} ended: ${said}`)));
    child.stdout.on("data", (text) => {
      said += text;
      const [, at] = address.exec(said) ?? [];
      if (!at) return;
      clearTimeout(late);
      found(at);
    });
  });
}

const stop = (child) =>
  new Promise((done) => {
    if (child.exitCode !== null) return done();
    child.on("exit", done);
    child.kill("SIGTERM");
  });

let code = 1;
try {
  cpSync(join(root, "examples/proton-app"), project, {
    recursive: true,
    filter: (from) => !from.endsWith(".proton"),
  });
  appendFileSync(join(project, "proton.toml"), '\ndatabase = "sqlite"\n');
  // The records its tests are about fill the database.
  const tests = readFileSync(join(project, "access.tests.toml"), "utf8");
  mkdirSync(join(project, "seeds"), { recursive: true });
  writeFileSync(join(project, "seeds/0001_tests.toml"), tests.split(/^\[\[/m)[0]);

  const atom = await start("run", /running\S* at (http:\/\/[\w.:]+)/);
  const studio = await start("serve", /(http:\/\/\S+token=\S+)/);
  code = spawnSync("node", [join(import.meta.dirname, "explorer.mjs"), atom, studio], {
    stdio: "inherit",
  }).status;
} finally {
  await Promise.all(left.map(stop));
  rmSync(project, { recursive: true, force: true });
}
process.exit(code ?? 1);
