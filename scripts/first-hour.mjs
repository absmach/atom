// The first hour with Atom, as someone new spends it: deploy the example app,
// start it, sign in, make a record, and see it as another person and not as a
// stranger.
//
//   node scripts/first-hour.mjs [path of proton]
//
// Needs Docker. Runs the image in ATOM_IMAGE, or the one `proton deploy`
// names. It works on a copy, and leaves nothing behind.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const root = resolve(import.meta.dirname, "..");
const proton = resolve(process.argv[2] ?? join(root, "proton/target/debug/proton"));
const port = process.env.ATOM_PORT ?? "18099";
const atom = `http://127.0.0.1:${port}`;

const project = mkdtempSync(join(tmpdir(), "first-hour-"));
// The image has a user of its own, who has to read it.
chmodSync(project, 0o755);
const run = (program, args, cwd = project) =>
  execFileSync(program, args, {
    cwd,
    env: { ...process.env, ATOM_PORT: port },
    stdio: ["ignore", "inherit", "inherit"],
  });
const compose = (...args) =>
  run("docker", ["compose", ...args], join(project, "deploy"));

async function send(method, path, token, body) {
  const answer = await fetch(atom + path, {
    method,
    headers: {
      "content-type": "application/json",
      ...(token && { authorization: `Bearer ${token}` }),
    },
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

const signIn = async (identifier, secret) =>
  (await ok("POST", "/auth/login", null, { identifier, secret })).token;

async function ready() {
  for (let left = 120; left > 0; left--) {
    const answer = await fetch(`${atom}/health/ready`).catch(() => null);
    if (answer?.ok) return;
    await sleep(1000);
  }
  throw new Error("Atom was not ready after two minutes");
}

async function firstHour() {
  const env = readFileSync(join(project, "deploy/.env"), "utf8");
  const secret = /^ADMIN_SECRET=(.*)$/m.exec(env)[1];
  const admin = await signIn("admin", secret);
  console.log("ok   the admin signs in with the password in deploy/.env");

  const { id: market } = await ok("POST", "/tenants", admin, { name: "Market" });
  const person = async (name, roles) => {
    const { id } = await ok("POST", "/entities", admin, { kind: "human", name });
    const password = `First-Hour-${name}-4821!`;
    await ok("PUT", `/entities/${id}/password`, admin, { password });
    if (roles) await ok("PUT", `/tenants/${market}/members/${id}`, admin, { roles });
    return { id, token: await signIn(name, password) };
  };
  const owner = await person("olive", ["provider"]);
  const guest = await person("gus", ["member"]);
  const stranger = await person("sam", null);
  console.log("ok   three people sign in, two of them members");

  const values = {
    owner: owner.id,
    slug: "olives-salon",
    name: "Olive's salon",
    category: "hairdresser",
  };
  const make = (who, more) =>
    send("POST", "/app/create", who.token, {
      tenant_id: market,
      model: "Business",
      values: { ...values, ...more },
    });
  const made = await make(owner);
  assert.equal(made.status, 201, JSON.stringify(made.body));
  assert.equal((await make(guest, { owner: guest.id, slug: "guss" })).status, 403);
  console.log("ok   the provider opens a business, and the guest may not");

  const list = (who) =>
    send("POST", "/app/list", who.token, { tenant_id: market, model: "Business" });
  const seen = await list(guest);
  assert.deepEqual(seen.body.items?.map((b) => b.name), ["Olive's salon"]);
  assert.equal((await list(stranger)).status, 403);
  console.log("ok   the guest sees it, and the stranger does not");
}

let started = false;
try {
  cpSync(join(root, "examples/proton-app"), project, { recursive: true });
  run(proton, ["deploy", project]);
  started = true;
  compose("up", "-d");
  await ready();
  await firstHour();
} catch (e) {
  if (started) compose("logs", "--tail", "40", "atom");
  throw e;
} finally {
  if (started) compose("down", "--volumes");
  rmSync(project, { recursive: true, force: true });
}
