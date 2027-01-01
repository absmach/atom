// What the typed clients refuse while you write: a field of another model, an
// amount added where Atom takes none, a number that may be too large for one.
// Compiles types.ts and types.go on clients written for examples/lending, and
// the programs of examples/shop.
//
//   node scripts/clients/types.mjs [path of atom]
//
// Needs Go, and `pnpm install`. It works on a copy, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  appendFileSync,
  copyFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const cli = resolve(process.argv[2] ?? join(root, "proton/target/debug/atom"));
const project = mkdtempSync(join(tmpdir(), "clients-types-"));

function run(program, args, cwd) {
  const { status, stdout, stderr, error } = spawnSync(program, args, { cwd, encoding: "utf8" });
  if (error) throw error;
  return { status, said: stdout + stderr };
}

try {
  cpSync(join(root, "examples/lending"), project, { recursive: true });
  appendFileSync(
    join(project, "proton.toml"),
    `
[clients]
typescript = "ts/atom.ts"
go = "go/atom/atom.go"

[jobs.photograph]
on = "Item"
role = "lending-jobs"
`,
  );
  // No example has a set.
  const models = join(project, "schema/app.cedarschema");
  const item = "entity Item in [Company] {\n";
  const own = readFileSync(models, "utf8");
  assert(own.includes(item));
  const tag = "entity Tag in [Company] { company: Company, name: String };\n";
  writeFileSync(models, own.replace(item, `${item}  tags: Set<Tag>,\n`) + tag);
  mkdirSync(join(project, "go/types"), { recursive: true });
  execFileSync(cli, ["client", project], { stdio: ["ignore", "ignore", "inherit"] });

  copyFileSync(join(here, "types.ts"), join(project, "ts/types.ts"));
  cpSync(join(root, "examples/shop/clients/typescript"), join(project, "ts/shop"), {
    recursive: true,
  });
  writeFileSync(join(project, "ts/package.json"), '{ "type": "module" }');
  const compilerOptions = {
    noEmit: true,
    strict: true,
    noUncheckedIndexedAccess: true,
    exactOptionalPropertyTypes: true,
    target: "es2022",
    module: "nodenext",
    allowImportingTsExtensions: true,
    lib: ["es2023", "dom"],
    typeRoots: [join(root, "ui/node_modules/@types")],
    types: ["node"],
  };
  const config = { compilerOptions, include: ["**/*.ts"] };
  writeFileSync(join(project, "ts/tsconfig.json"), JSON.stringify(config));
  const tsc = join(root, "node_modules/typescript/bin/tsc");
  const typescript = run(process.execPath, [tsc, "-p", join(project, "ts")]);
  assert.equal(typescript.status, 0, typescript.said);
  console.log("ok   TypeScript");

  const go = join(project, "go");
  const text = readFileSync(join(here, "types.go"), "utf8");
  writeFileSync(join(go, "go.mod"), "module example.com/lending\n\ngo 1.25\n");
  writeFileSync(join(go, "types/main.go"), text);
  const refused = text.split("\n").flatMap((line, i) => (line.endsWith("// refused") ? i + 1 : []));
  // -e: every error, not the first ten.
  const { said } = run("go", ["build", "-gcflags=-e", "-o", "/dev/null", "./types"], go);
  const errors = [...said.matchAll(/^types\/main\.go:(\d+):/gm)].map((m) => Number(m[1]));
  assert.deepEqual([...new Set(errors)], refused, said);
  console.log("ok   Go");
} finally {
  rmSync(project, { recursive: true, force: true });
}
