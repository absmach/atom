// Studio in a browser, against `proton serve` on a copy of an example
// project: how it is opened, each tab, a database made from nothing, and a
// window opened again where the last was left.
//
//   node e2e/studio.mjs <proton> <project> [chromium]
//
// <proton> is the `proton` program, beside the `proton-server` it runs;
// the pages are Studio's `dist`, built first. Without [chromium], the one
// Playwright installed is used.

import { spawn } from "node:child_process";
import {
  chmodSync,
  cpSync,
  existsSync,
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

const [proton, example, executablePath] = process.argv.slice(2);
if (!proton || !example) {
  console.error("usage: node e2e/studio.mjs <proton> <project> [chromium]");
  process.exit(2);
}
const pages = resolve(dirname(fileURLToPath(import.meta.url)), "../dist");
const scratch = mkdtempSync(join(tmpdir(), "studio-e2e-"));
const dir = join(scratch, "project");
cpSync(example, dir, { recursive: true });
// Stand-ins for the agents. In a terminal each says it is there, then gives
// back what it is sent; asked for a turn, it does one of two things.
const agents = join(scratch, "bin");
/** What `claude --print` says for `answer`. */
const printed = (answer) =>
  [
    {
      type: "assistant",
      message: { content: [{ type: "text", text: JSON.stringify(answer) }] },
    },
    { type: "result", is_error: false },
  ]
    .map((line) => `echo '${JSON.stringify(line)}'`)
    .join("\n");
/** What it says for a turn, before and after its work. */
const turned = (
  work,
) => `echo '{"type":"system","subtype":"init","session_id":"s1"}'
${work}
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"All of it is there."}]}}'
echo '{"type":"result","is_error":false}'`;
const STAND_IN = `#!/bin/bash
case "$*" in
*"Draft the plan"*)
${printed({ app: "A library.", records: ["Book: title"], access: ["admin: everything"], never: ["A guest never lends"], parts: ["Files"] })};;
*"Build a new Atom app"*)
# At work until it is told that it is done.
${turned("until [ -e .proton/finished ]; do sleep 0.2; done")};;
*"leave a mark"*)
${turned("echo left > mark.txt")};;
*--print*)
${printed({ questions: [{ question: "Who lends?", options: ["Members", "Guests"] }] })};;
*)
echo 'stand-in agent ready'
while IFS= read -r line; do
echo "$line"
# Told to, it lets everyone read every review.
if [ "$line" = widen ]; then
printf '\\033]0;⠋ widening\\007'
echo 'permit (principal, action == Action::"read", resource is Review);' > schema/widened.cedar
sleep 2
printf '\\033]0;✳ widened\\007'
fi
done;;
esac
`;
mkdirSync(agents);
for (const name of ["claude", "codex", "opencode", "pi"]) {
  const file = join(agents, name);
  writeFileSync(file, STAND_IN);
  chmodSync(file, 0o755);
}
const env = {
  ...process.env,
  HOME: join(scratch, "home"),
  PATH: `${agents}:${process.env.PATH}`,
  ATOM_STUDIO_DIR: pages,
};

let failed = 0;
const check = (what, ok, more = "") => {
  if (!ok) failed++;
  console.log(
    `${ok ? "ok" : "FAILED"}: ${what}${ok || !more ? "" : ` (${more})`}`,
  );
};

/** `proton serve` on a project, and the address it prints. */
function serve(cwd = dir) {
  return new Promise((ok, fail) => {
    const p = spawn(resolve(proton), ["serve", "."], { cwd, env });
    let said = "";
    const take = (d) => {
      said += d;
      const url = /http:\/\/\S+#token=\S+/.exec(said)?.[0];
      if (url) ok({ p, url });
    };
    p.stdout.on("data", take);
    p.stderr.on("data", take);
    p.on("exit", (code) =>
      fail(new Error(`proton serve ended (${code}): ${said}`)),
    );
  });
}

/** What the server answers. Not asked in the page: a browser drops requests
 * while Docker makes the app's network. */
async function answer(url, path) {
  const { origin, hash } = new URL(url);
  const token = new URLSearchParams(hash.slice(1)).get("token");
  const headers = { authorization: `Bearer ${token}` };
  return (await fetch(`${origin}/api${path}`, { headers })).json();
}

async function stop({ p }) {
  p.removeAllListeners("exit");
  const ended = new Promise((r) => p.on("exit", r));
  p.kill("SIGTERM");
  await ended;
}

const browser = await chromium.launch(executablePath ? { executablePath } : {});
let server = await serve();
let page;
try {
  page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const { origin } = new URL(server.url);

  // Without its token, Studio says how to open it, and asks nothing.
  const asked = [];
  page.on("request", (r) => r.url().includes("/api/") && asked.push(r.url()));
  await page.goto(`${origin}/`);
  const heading = page.getByRole("heading", {
    name: "Open Studio from its address",
  });
  check("without a token it says how to open it", await heading.isVisible());
  check(
    "without a token it asks nothing",
    asked.length === 0,
    asked.join(", "),
  );
  await page.getByLabel("The address Proton printed").fill(server.url);
  await page.getByRole("button", { name: "Open" }).click();

  // Tabs carry a dot that says how they are: their names begin so.
  const tab = (name) =>
    page.getByRole("link", { name: new RegExp(`^${name}\\b`) }).first();
  await tab("Design").waitFor();
  check("a pasted address opens Studio", await tab("Design").isVisible());

  for (const [name, shows] of [
    ["Design", /models?|Model/],
    ["Access", /Playground|Roles/],
    ["UI", /Screens|screens/],
    ["Run", /Start|Run/],
  ]) {
    await tab(name).click();
    // The news stream stays open: no moment of no requests comes.
    const seen = await page
      .locator("main")
      .getByText(shows)
      .first()
      .waitFor({ timeout: 20_000 })
      .then(
        () => true,
        () => false,
      );
    const text = await page.locator("main").innerText();
    check(`${name} shows itself`, seen, text.slice(0, 120));
  }

  // A database from nothing: its tables, then the rows of one.
  await tab("Data").click();
  const make = page.getByRole("button", { name: "Make the database" });
  await make.waitFor();
  // SQLite, which needs no Docker.
  await page
    .getByRole("combobox")
    .filter({ hasText: /PostgreSQL|SQLite/ })
    .first()
    .click();
  await page.getByRole("option", { name: "SQLite" }).click();
  await page.getByText(/Studio makes one \(SQLite/).waitFor();
  await make.click();
  const tables = page.getByText(/^Tables · \d+/i);
  await tables.waitFor({ timeout: 60_000 });
  check(
    "the database is made, and its tables listed",
    await tables.isVisible(),
  );
  await page
    .locator("main")
    .getByRole("button", { name: "Run" })
    .first()
    .waitFor();
  check(
    "a table's rows can be read",
    await page
      .locator("main")
      .getByRole("button", { name: "Run" })
      .first()
      .isVisible(),
  );

  // The access tests run, and say how they did.
  await tab("Access").click();
  await page
    .getByRole("tab", { name: "Tests" })
    .or(page.getByRole("link", { name: "Tests" }))
    .first()
    .click();
  const said = page.getByText(/\d+ (pass|fail)/).first();
  await said.waitFor({ timeout: 60_000 });
  check("the access tests say how they did", await said.isVisible());

  // An agent's terminal in a window of its own, and back in the pane.
  await page.getByRole("button", { name: "Agents", exact: true }).click();
  const pane = page.getByRole("complementary", { name: "Agents" });
  // Asked for a turn, it is followed to its end, and undone.
  await pane.getByRole("combobox", { name: "Agent" }).click();
  await page.getByRole("option", { name: "Claude Code" }).click();
  await pane.getByLabel("Ask the agent").fill("leave a mark");
  await pane.getByLabel("Ask the agent").press("Enter");
  await pane.getByText("Done", { exact: true }).waitFor({ timeout: 60_000 });
  check(
    "a turn shows what was said and which files changed",
    (await pane.getByText("All of it is there.").isVisible()) &&
      (await pane.getByText("mark.txt").isVisible()) &&
      existsSync(join(dir, "mark.txt")),
  );
  await page.screenshot({
    path: join(process.env.E2E_SHOTS ?? scratch, "studio-turn.png"),
  });
  await pane.getByRole("button", { name: "Undo" }).click();
  await pane.getByText("Undone", { exact: true }).waitFor({ timeout: 20_000 });
  check("and is undone", !existsSync(join(dir, "mark.txt")));
  // The pane starts no terminal, but has a tab for one that runs.
  await page.evaluate(() =>
    fetch("/api/terminals", {
      method: "POST",
      headers: {
        authorization: `Bearer ${localStorage.getItem("proton-token")}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ kind: "claude", size: [100, 30] }),
    }),
  );
  await pane.getByRole("button", { name: "Claude Code", exact: true }).click();
  await pane.getByText("stand-in agent ready").waitFor({ timeout: 20_000 });
  // Dragged wide in a large window, it still fits a small one.
  const edge = pane.getByRole("separator");
  await edge.focus();
  for (let i = 0; i < 20; i++) await edge.press("ArrowLeft");
  await page.setViewportSize({ width: 900, height: 700 });
  const fits = await page.evaluate(
    () =>
      document
        .querySelector('aside[aria-label="Agents"]')
        .getBoundingClientRect().right <= innerWidth &&
      document.body.scrollWidth <= innerWidth,
  );
  check("the agents' pane stays inside a smaller window", fits);
  await page.setViewportSize({ width: 1280, height: 800 });
  const [popped] = await Promise.all([
    page.context().waitForEvent("page"),
    pane.getByRole("button", { name: /^Pop out/ }).click(),
  ]);
  await popped.waitForLoadState();
  const there = await popped
    .getByText("stand-in agent ready")
    .waitFor({ timeout: 20_000 })
    .then(
      () => true,
      () => false,
    );
  check(
    "a terminal pops out into a window of its own",
    there && new URL(popped.url()).pathname.startsWith("/terminal/"),
    popped.url(),
  );
  check(
    "the pane says where it went",
    await pane.getByText("It is in a window of its own.").isVisible(),
  );
  await popped.close();
  const home = await pane
    .getByText("stand-in agent ready")
    .waitFor({ timeout: 10_000 })
    .then(
      () => true,
      () => false,
    );
  check("closing its window brings it back to the pane", home);

  // What an agent widens waits for the person, in every window.
  const [other] = await Promise.all([
    page.context().waitForEvent("page"),
    page.evaluate(() => {
      open("/access?view=changes");
    }),
  ]);
  const same = other.getByText(/^Nobody may do more than you accepted/);
  await same.waitFor({ timeout: 30_000 });
  await pane.locator("textarea").first().focus();
  await page.keyboard.type("widen\n");
  const shows = (what) =>
    what.waitFor({ timeout: 30_000 }).then(
      () => true,
      () => false,
    );
  const wider = /access to Review widened/i;
  check(
    "access that an agent widened is what comes next",
    await shows(page.getByText(wider).first()),
  );
  await page.getByRole("link", { name: "Review", exact: true }).click();
  check(
    "the change is shown with an example",
    (await shows(page.locator("main").getByText(wider))) &&
      (await page.getByText("Example", { exact: true }).isVisible()),
  );
  await other.locator("main").getByText(wider).waitFor({ timeout: 30_000 });
  await page.getByRole("button", { name: "Accept", exact: true }).click();
  check(
    "accepting it clears it in every window",
    (await shows(same)) && (await shows(page.getByText(/^Nobody may do more/))),
  );
  await other.close();
  await pane.getByRole("button", { name: /^Stop/ }).click();
  await page.getByRole("button", { name: "Agents", exact: true }).click();

  // Left on the canvas, Studio is found there when opened again.
  await tab("UI").click();
  await page
    .getByRole("tab", { name: /^Canvas/ })
    .or(page.getByRole("link", { name: /^Canvas/ }))
    .first()
    .click();
  await page.waitForTimeout(1200);
  const left = await page.evaluate(() => location.pathname + location.search);
  await page.close();
  await stop(server);
  const kept = JSON.parse(
    readFileSync(join(dir, ".proton/studio.json"), "utf8"),
  );
  check(
    "how Studio was left is kept with the project",
    kept.path === left,
    JSON.stringify(kept),
  );

  server = await serve();
  const again = await browser.newPage({
    viewport: { width: 1280, height: 800 },
  });
  again.on("pageerror", (e) => errors.push(e.message));
  const url = new URL(server.url);
  await again.goto(`${url.origin}/${url.hash}`);
  await again
    .waitForFunction((at) => location.pathname + location.search === at, left, {
      timeout: 10_000,
    })
    .catch(() => {});
  const back = await again.evaluate(() => location.pathname + location.search);
  check(
    "opened again where it was left",
    back === left,
    `${back}, not ${left}`,
  );
  await again.close();
  await stop(server);

  // An empty folder: from a document to a plan, and to an agent building it.
  const empty = join(scratch, "library");
  mkdirSync(empty);
  const spec = join(scratch, "spec.md");
  writeFileSync(spec, "A library lends books.");
  server = await serve(empty);
  page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(server.url);
  await page.getByRole("heading", { name: "Which agent" }).waitFor();
  await page.getByRole("button", { name: /^Codex/ }).click();
  await page
    .getByRole("heading", { name: "What do you want to build?" })
    .waitFor();
  check(
    "the agent is chosen first, and kept",
    /Codex/.test(
      await page.getByRole("combobox", { name: "Agent" }).innerText(),
    ),
  );
  // The rest is asked of the stand-in that speaks Claude Code's way.
  await page.getByRole("combobox", { name: "Agent" }).click();
  await page.getByRole("option", { name: "Claude Code" }).click();
  await page.locator("input[type=file]").setInputFiles(spec);
  await page.getByText("spec.md").waitFor();
  await page.getByRole("button", { name: "Continue" }).click();
  const members = page.getByRole("button", { name: "Members" });
  await members.waitFor({ timeout: 20_000 });
  check("an agent's questions about a document are asked", true);
  await members.click();
  await page.getByRole("button", { name: "Draft the plan" }).click();
  const records = page.getByLabel("What it keeps");
  await records.waitFor({ timeout: 20_000 });
  check(
    "the plan is there to correct",
    (await records.inputValue()) === "Book: title",
  );
  await records.fill("Book: title, author");
  await page.getByRole("button", { name: "Build it" }).click();
  await page
    .getByRole("complementary", { name: "Agents" })
    .getByText("Working…")
    .waitFor({ timeout: 20_000 });
  const plan = readFileSync(join(empty, ".proton/new-app.md"), "utf8");
  check(
    "the agent begins with the plan as it was corrected",
    /Book: title, author/.test(plan) && /- Files/.test(plan),
    plan,
  );
  check(
    "what is built so far is shown",
    await page
      .getByRole("heading", { name: "Your app is being built" })
      .isVisible(),
  );

  // The agent's work, as if it was done: once the agent stops the database is
  // made of it, the app is started, and how it should look is asked, without
  // a click.
  for (const part of ["migrations", "schema", "access.tests.toml"])
    cpSync(join(example, part), join(empty, part), { recursive: true });
  mkdirSync(join(empty, "seeds"));
  writeFileSync(
    join(empty, "seeds/0001_demo.toml"),
    `[fixtures]
Marketplace = [{ id = 1, name = "Services", alias = "services" }]
Human = [{ id = 10, name = "Mia" }]
Membership = [{ id = 1, marketplace = 1, principal = "human:10", roles = ["provider"] }]
`,
  );
  writeFileSync(
    join(empty, "proton.toml"),
    'runtime = "atom"\ndatabase = "sqlite"\n',
  );
  // All but the database holds, and the agent is still at it.
  await page
    .getByText("Building", { exact: true })
    .locator("..")
    .getByLabel("Holds")
    .nth(4)
    .waitFor({ timeout: 60_000 });
  await page.waitForTimeout(4000);
  check(
    "nothing goes on while the agent is at work",
    new URL(page.url()).pathname !== "/ui" &&
      !existsSync(join(empty, ".proton/atom.sqlite")),
    page.url(),
  );
  // A browser drops requests while Docker makes the app's network: here one
  // for sure, of what is opened next.
  let dropped = 0;
  await page.route("**/api/ui", (r) =>
    dropped++ ? r.continue() : r.abort("connectionreset"),
  );
  writeFileSync(join(empty, ".proton/finished"), "");
  const quiz = page.getByRole("button", { name: "Make the UI" });
  await quiz.waitFor({ timeout: 60_000 });
  const run = await answer(server.url, "/run");
  check("the app is run on it", run.on, JSON.stringify(run));
  check(
    "once it is built the app starts and its look is asked",
    new URL(page.url()).pathname === "/ui",
    page.url(),
  );
  await page.screenshot({
    path: join(process.env.E2E_SHOTS ?? scratch, "studio-look.png"),
  });
  // Which screens there will be, and one fewer.
  await page.getByRole("button", { name: /^\d+ screens$/ }).click();
  const screens = page.getByRole("list", { name: "Screens" });
  const count = () => screens.getByRole("listitem").count();
  await screens.waitFor();
  const all = await count();
  const leave = screens.getByRole("button", { name: /^Leave out/ });
  const gone = (await leave.first().getAttribute("aria-label")).slice(10);
  await leave.first().click();
  const add = page.getByRole("button", { name: `Add ${gone}`, exact: true });
  await add.waitFor();
  check(
    "a screen is left out before the UI is made",
    (await count()) === all - 1,
    `${await count()} of ${all}`,
  );
  await add.click();
  await add.waitFor({ state: "detached" });
  check("and taken again", (await count()) === all);

  // The offers are the engine's and the pictures are the page's.
  const bare = [];
  for (const [name, offered] of [
    ["Layout", 9],
    ["Feel", 3],
    ["Type", 40],
    ["Mostly used on", 2],
  ]) {
    const cards = page.getByRole("group", { name, exact: true });
    const more = cards.getByRole("button", { name: / more$/ });
    if (await more.count()) await more.click();
    const drawn = await cards
      .locator("button:has(> [aria-hidden=true]:first-child)")
      .count();
    if (drawn !== offered) bare.push(`${name}: ${drawn} of ${offered}`);
  }
  check("every choice of look is drawn", !bare.length, bare.join(", "));
  // A UI in which the last check found a problem: the way there is the canvas.
  const id = (await answer(server.url, "/ui")).plan[0];
  mkdirSync(join(empty, ".proton/ui"), { recursive: true });
  writeFileSync(
    join(empty, ".proton/ui/report.json"),
    JSON.stringify({
      visits: [
        {
          screen: id.id,
          role: id.roles[0],
          person: "Mia",
          path: "/",
          problems: ["the title is not shown"],
          notes: [],
          picture: null,
        },
      ],
    }),
  );
  writeFileSync(join(empty, "ui/ui.toml"), 'dev = "true"\n');
  await page.reload();
  await page.getByRole("link", { name: "Show me" }).click();
  const panel = page.getByRole("complementary", { name: "Check" });
  const why = panel.getByText("the title is not shown");
  await why.waitFor({ timeout: 20_000 });
  check(
    "what the check found is beside the canvas",
    /panel=check/.test(page.url()) &&
      (await panel
        .getByRole("button", { name: "Have the agent fix it" })
        .isVisible()),
    page.url(),
  );
  await page.screenshot({
    path: join(process.env.E2E_SHOTS ?? scratch, "studio-check.png"),
  });
  check("no page errors", errors.length === 0, errors.join("; "));
} catch (e) {
  // Where it stopped, for whoever reads why.
  const shot = join(process.env.E2E_SHOTS ?? ".", "studio-e2e-failed.png");
  await page?.screenshot({ path: shot }).catch(() => {});
  console.log(
    `FAILED: ${e.message.split("\n")[0]} (the page as it was: ${shot})`,
  );
  failed++;
} finally {
  await browser.close();
  await stop(server).catch(() => {});
  rmSync(scratch, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
