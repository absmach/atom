// A new project, out and then changed, as someone does it from the deployment
// guide: `atom new`, `atom deploy`, and again after a change to a rule, to the
// code of an operation and to the model. Each time the Atom that runs is of the
// change, and the records stay. Where nothing changed, nothing starts anew.
//
//   node scripts/redeploy.mjs [path of atom]
//
// Needs Docker. Runs the image in ATOM_IMAGE, or the one `atom deploy` names.
// It works in a folder of its own, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const root = resolve(import.meta.dirname, "..");
const cli = resolve(process.argv[2] ?? join(root, "proton/target/debug/atom"));
const ports = { CONSOLE_PORT: "18097", WEB_PORT: "18096" };
const atom = `http://127.0.0.1:${ports.CONSOLE_PORT}`;

const home = mkdtempSync(join(tmpdir(), "redeploy-"));
// The image has a user of its own, who has to read it.
chmodSync(home, 0o755);
const project = join(home, "notes");
// Compose knows a deployment by the name of its folder, and this one goes with its
// volumes: never those of an app that has the same name.
const env = { ...process.env, ...ports, COMPOSE_PROJECT_NAME: basename(home).toLowerCase() };
const run = (program, args, cwd = home) =>
  execFileSync(program, args, { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
const compose = (...args) => run("docker", ["compose", ...args], join(project, "deploy"));
const file = (name) => join(project, name);

function change(name, from, to) {
  const text = readFileSync(file(name), "utf8");
  assert(text.includes(from), `${name} has no ${from}`);
  writeFileSync(file(name), text.replace(from, () => to));
}

async function send(method, path, token, body) {
  const answer = await fetch(atom + path, {
    method,
    headers: { "content-type": "application/json", ...(token && { authorization: `Bearer ${token}` }) },
    body: body && JSON.stringify(body),
  });
  const text = await answer.text();
  return { status: answer.status, body: text ? JSON.parse(text) : null };
}

async function ok(...request) {
  const { status, body } = await send(...request);
  assert(status < 300, `${request[0]} ${request[1]}: ${status} ${JSON.stringify(body)}`);
  return body;
}

/** Deploy the project as it is, and wait: the container of Atom. */
async function deploy() {
  const said = run(cli, ["deploy", project]);
  const digest = /the app it runs: this is (\w+)/.exec(said)[1];
  compose("up", "-d", "--build", "--quiet-pull");
  for (let left = 120; ; left--) {
    const answer = await fetch(`${atom}/health/ready`).catch(() => null);
    if (answer?.ok) {
      const { app_contract: app } = await answer.json();
      assert(app.message.startsWith(`app ${digest}: `), `${app.message}, and ${digest} was deployed`);
      return compose("ps", "-q", "atom").trim();
    }
    assert(left > 0, "Atom was not ready after two minutes");
    await sleep(1000);
  }
}

async function changes() {
  // The model says what it lacks, as the guide does.
  run(cli, ["migrate", project, "--dialect", "postgres"]);
  const first = await deploy();
  console.log("ok   a new project is out");

  const secret = /^ADMIN_SECRET=(.*)$/m.exec(readFileSync(file("deploy/.env"), "utf8"))[1];
  const signIn = async (identifier, secret) =>
    (await ok("POST", "/auth/login", null, { identifier, secret })).token;
  const admin = await signIn("admin", secret);
  const { id: team } = await ok("POST", "/tenants", admin, { name: "Team" });
  const person = async (name) => {
    const { id } = await ok("POST", "/entities", admin, { kind: "human", name });
    const password = `Redeploy-${name}-4821!`;
    await ok("PUT", `/entities/${id}/password`, admin, { password });
    await ok("PUT", `/tenants/${team}/members/${id}`, admin, { roles: ["member"] });
    return { id, token: await signIn(name, password) };
  };
  const [ana, ben] = [await person("ana"), await person("ben")];
  const values = { author: ana.id, title: "Draft" };
  const { id: note } = await ok("POST", "/app/create", ana.token, { tenant_id: team, model: "Note", values });
  const seen = async () => {
    const { items } = await ok("POST", "/app/list", ben.token, { tenant_id: team, model: "Note" });
    return items.map((n) => n.title);
  };
  assert.deepEqual(await seen(), []);

  assert.equal(await deploy(), first);
  console.log("ok   deployed again without a change, nothing starts anew");

  change("schema/access.cedar", "(resource.shared || resource.author == principal)", "true");
  const ruled = await deploy();
  assert.notEqual(ruled, first);
  assert.deepEqual(await seen(), ["Draft"]);
  console.log("ok   a changed rule is the one that runs, and the record is there");

  appendFileSync(file("proton.toml"), '\n[operations."Note.retitle"]\nresult = "Note"\nhandler = "operations/retitle.ts#retitle"\n');
  appendFileSync(file("schema/app.cedarschema"), '\naction "retitle" appliesTo { principal: [Human], resource: [Note] };\n');
  appendFileSync(file("schema/access.cedar"), '\npermit (principal, action == Action::"retitle", resource is Note)\nwhen { principal in resource.team.member && resource.author == principal };\n');
  mkdirSync(file("operations"));
  writeFileSync(
    file("operations/retitle.ts"),
    'import type { Operation } from "./atom"\n\nexport const retitle: Operation<"Note.retitle"> = async ({ db, target }) => {\n  await db.Note.update(target, { title: "One" })\n  return target\n}\n',
  );
  const retitle = () => ok("POST", "/app/execute", ana.token, { tenant_id: team, operation: "Note.retitle", id: note });
  const coded = await deploy();
  await retitle();
  assert.deepEqual(await seen(), ["One"]);
  change("operations/retitle.ts", '"One"', '"Two"');
  assert.notEqual(await deploy(), coded);
  await retitle();
  assert.deepEqual(await seen(), ["Two"]);
  console.log("ok   changed code of an operation is what runs");

  change("schema/app.cedarschema", "text?: String,", "text?: String,\n  pages?: Long,");
  run(cli, ["migrate", project, "--dialect", "postgres", "--name", "pages"]);
  await deploy();
  const set = { model: "Note", tenant_id: team, id: note, values: { pages: 3 } };
  await ok("POST", "/app/update", ana.token, set);
  const now = await ok("POST", "/app/get", ana.token, { model: "Note", tenant_id: team, id: note });
  assert.deepEqual([now.title, now.pages], ["Two", 3]);
  console.log("ok   a migration ran, and the record is there");
}

let started = false;
try {
  run(cli, ["new", project]);
  started = true;
  await changes();
} catch (e) {
  if (started) console.error(compose("logs", "--tail", "40", "atom"));
  throw e;
} finally {
  if (started) compose("down", "--volumes", "--rmi", "local");
  rmSync(home, { recursive: true, force: true });
}
