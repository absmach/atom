// The typed clients of examples/shop on a running Atom: what two programs, in
// TypeScript and in Go, get done with them, one after the other, and that
// nothing is changed or left out on the way (scripts/clients).
//
//   node scripts/clients.mjs [path of atom]
//
// Needs Docker and Go. Runs the image in ATOM_IMAGE, or the one of Proton's
// version. It works on a copy, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFile, execFileSync, spawn } from "node:child_process";
import {
  appendFileSync,
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";

const root = resolve(import.meta.dirname, "..");
const cli = resolve(process.argv[2] ?? join(root, "proton/target/debug/atom"));

const project = mkdtempSync(join(tmpdir(), "clients-"));
cpSync(join(root, "examples/shop"), project, {
  recursive: true,
  filter: (from) => !from.endsWith(".proton"),
});
const edges = join(root, "scripts/clients/edges");
cpSync(`${edges}.ts`, join(project, "clients/typescript/edges.ts"));
cpSync(`${edges}.go`, join(project, "clients/go/edges/main.go"));
const worker = join(root, "scripts/clients/worker");
cpSync(`${worker}.ts`, join(project, "clients/typescript/worker.ts"));
cpSync(`${worker}.go`, join(project, "clients/go/worker/main.go"));
// A price may be beyond 2^53 here. Its column is the same.
const models = join(project, "schema/app.cedarschema");
const large = readFileSync(models, "utf8").replace("price: Long", '@type("bigint") price: Long');
assert(large.includes("bigint"));
// Labels are printed by a server of the shop's own.
writeFileSync(
  models,
  `${large}
entity Label in [Shop] { shop: Shop, item: Item, copies: Long, text?: String };
`,
);
appendFileSync(
  join(project, "schema/access.cedar"),
  `
permit (principal, action in [Action::"read", Action::"create"], resource is Label)
when { principal in resource.shop.admin };
permit (principal, action in [Action::"read", Action::"update"], resource is Label)
when { context.platform_roles.contains("label-printer") };
permit (principal, action == Action::"read", resource is Item)
when { context.platform_roles.contains("label-printer") };
`,
);
appendFileSync(
  join(project, "proton.toml"),
  '\n[jobs.print_label]\nafter = "Label.create"\non = "Label"\nrole = "label-printer"\n',
);
// Ana is in more shops than a page holds.
const more = Array.from({ length: 120 }, (_, i) => 1000 + i);
writeFileSync(
  join(project, "seeds/0002_more.toml"),
  `[fixtures]
Shop = [${more.map((id) => `{ id = ${id}, name = "Shop ${id}" }`).join(", ")}]
Membership = [${more.map((id) => `{ id = ${id}, shop = ${id}, principal = "human:10", roles = ["admin"] }`).join(", ")}]
`,
);
execFileSync(cli, ["migrate", project, "--dialect", "sqlite"], { stdio: ["ignore", "ignore", "inherit"] });
const app = spawn(cli, ["run", project], { stdio: ["ignore", "pipe", "inherit"] });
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
    ended.then(() => failed(new Error(`atom run ended:\n${said}`)));
  });

/** What Atom answers the person who runs it. */
async function admin(url) {
  const call = async (method, path, body, token) => {
    const headers = { "content-type": "application/json", authorization: `Bearer ${token}` };
    const answer = await fetch(url + path, { method, headers, body: body && JSON.stringify(body) });
    assert(answer.ok, `${method} ${path}: ${answer.status}`);
    return answer.json().catch(() => null);
  };
  const as = { identifier: "admin", secret: "atom-development" };
  const { token } = await call("POST", "/auth/login", as);
  return (method, path) => call(method, path, undefined, token);
}

try {
  const url = await address();
  const ask = await admin(url);
  const ben = await fetch(`${url}/auth/login`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ identifier: "Ben", secret: "atom-development" }),
  });
  await ask("PUT", `/platform-roles/${(await ben.json()).entity_id}/label-printer`);
  for (const [language, folder, program, main, edges, worker] of [
    ["TypeScript", "typescript", process.execPath, ["main.ts"], ["edges.ts"], ["worker.ts"]],
    ["Go", "go", "go", ["run", "."], ["run", "./edges"], ["run", "./worker"]],
  ]) {
    // Not `execFileSync`: this process would not see meanwhile that Atom closes
    // its idle connection, and ask over it.
    const run = async (args) => {
      const cwd = join(project, "clients", folder);
      return (await promisify(execFile)(program, [...args, url], { cwd })).stdout;
    };
    const said = await run(main);
    for (const line of [
      "renamed twice at once: Blue Mug, 300 ml",
      "reserved 2 of Blue Mug, 300 ml for 1800, 3 left",
      "4 more: only 3 left",
      "50 more: at most 5 at a time",
      "Ben deletes it: 403",
    ]) {
      assert(said.includes(`${line}\n`), `${language}: "${line}" is not in\n${said}`);
    }
    assert.equal(await run(edges), "nothing changed, nothing left out\n");
    assert.equal(await run(worker), "4 labels printed, 1 given up\n");
    console.log(`ok   ${language}`);
  }
  const { items } = await ask("GET", "/app/jobs?job=print_label");
  assert.deepEqual(
    items.map((job) => [job.state, job.error]),
    Array(2).fill(["failed", "no copies"]),
  );
  // The history says what the writes were for.
  const { items: wrote } = await ask("GET", "/audit-logs?event=app.record.update&limit=100");
  assert.equal(wrote.filter((of) => of.details.job === "print_label").length, 8);
} finally {
  app.kill("SIGTERM");
  await ended;
  rmSync(project, { recursive: true, force: true });
}
