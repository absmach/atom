// How light and quick Studio and the Atom it runs are, on a copy of an
// example project: the server's memory, threads and CPU at rest and after
// use, how long Studio takes to open and to change tabs, and Atom's
// footprint and answers once the app runs. Each number is held to the
// budget in e2e/bench-budget.json.
//
//   node e2e/bench.mjs <proton> <project> [chromium]
//
// BENCH_OUT=file.json keeps the numbers; BENCH_ROUNDS (5) how often each
// is taken. Memory and threads are read from /proc, on Linux only.

import { execFileSync, spawn } from "node:child_process";
import {
  appendFileSync,
  cpSync,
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
  console.error("usage: node e2e/bench.mjs <proton> <project> [chromium]");
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const budget = JSON.parse(
  readFileSync(join(here, "bench-budget.json"), "utf8"),
);
const rounds = Number(process.env.BENCH_ROUNDS ?? 5);
const scratch = mkdtempSync(join(tmpdir(), "studio-bench-"));
const dir = join(scratch, "project");
cpSync(example, dir, {
  recursive: true,
  filter: (f) => !/node_modules|[/\\]\.proton[/\\]/.test(f),
});
// On SQLite, which needs nothing else to run.
const toml = join(dir, "proton.toml");
if (!/^database\s*=/m.test(readFileSync(toml, "utf8")))
  appendFileSync(toml, '\ndatabase = "sqlite"\n');
const env = {
  ...process.env,
  HOME: join(scratch, "home"),
  ATOM_STUDIO_DIR: resolve(here, "../dist"),
};

const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const linux = process.platform === "linux";
const TICK_MS = linux ? 1000 / Number(execFileSync("getconf", ["CLK_TCK"])) : 0;

/** A process's memory (MB), threads, and CPU time so far (ms). */
function usage(pid) {
  if (!linux) return null;
  const status = readFileSync(`/proc/${pid}/status`, "utf8");
  const field = (k) => Number(new RegExp(`${k}:\\s+(\\d+)`).exec(status)?.[1]);
  const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
  const [utime, stime] = stat
    .slice(stat.lastIndexOf(")") + 2)
    .split(" ")
    .slice(11, 13);
  return {
    mb: Math.round(field("VmRSS") / 102.4) / 10,
    threads: field("Threads"),
    cpuMs: (Number(utime) + Number(stime)) * TICK_MS,
  };
}

/** Memory and threads, and the CPU it takes while nothing is asked of it. */
async function atRest(pid, ms = 5000) {
  const before = usage(pid);
  if (!before) return null;
  await sleep(ms);
  const after = usage(pid);
  return {
    mb: after.mb,
    threads: after.threads,
    idleCpuMs: after.cpuMs - before.cpuMs,
  };
}

const docker = (...args) =>
  execFileSync("docker", args, { encoding: "utf8", stdio: "pipe" }).trim();

function hasAtom() {
  const version = /^version = "(.*)"/m.exec(
    readFileSync(join(here, "../../../Cargo.toml"), "utf8"),
  )[1];
  const image = process.env.ATOM_IMAGE || `ghcr.io/absmach/atom:${version}`;
  try {
    docker("image", "inspect", image);
    return true;
  } catch {
    return false;
  }
}

/** The process of the Atom that the run started, as this machine sees it. */
function inDocker() {
  const id = docker(
    "ps",
    "-q",
    "--filter",
    "label=com.docker.compose.service=atom",
    "--filter",
    `volume=${dir}`,
  );
  return id && Number(docker("inspect", "--format", "{{.State.Pid}}", id));
}

/** In the page: `window.shown` is the time from the next click to `source`
 * being seen in the page's main part. Playwright's own wait looks 270 ms
 * after it starts and then only at 770, so it would make 300 ms into 800. */
function untilShown(source) {
  const text = new RegExp(source);
  const seen = () =>
    [...document.querySelectorAll("main *")].some(
      (el) =>
        text.test(el.textContent) &&
        ![...el.children].some((child) => text.test(child.textContent)) &&
        el.checkVisibility({ visibilityProperty: true }),
    );
  window.shown = new Promise((ok, fail) => {
    const clicked = () => {
      const t = performance.now();
      const look = () => {
        const ms = performance.now() - t;
        if (seen()) ok(ms);
        else if (ms > 30000) fail(new Error(`${source} was not shown`));
        else requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    };
    addEventListener("click", clicked, { capture: true, once: true });
  });
}

function serve() {
  return new Promise((ok, fail) => {
    const p = spawn(resolve(proton), ["serve", "."], { cwd: dir, env });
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

execFileSync(resolve(proton), ["db", "reset", "."], {
  cwd: dir,
  env,
  stdio: "ignore",
});
const browser = await chromium.launch(executablePath ? { executablePath } : {});
const server = await serve();
const { origin } = new URL(server.url);
const token = new URL(server.url).hash.replace("#token=", "");
const api = (path, init = {}) =>
  fetch(`${origin}/api${path}`, {
    ...init,
    headers: {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    },
  });
const out = { studio: {}, atom: {} };
try {
  await sleep(2000);
  out.studio.rest = await atRest(server.p.pid);

  /** Time from asking for `path` to `text` being shown, cold and warm. */
  async function open(path, text) {
    const cold = [];
    const warm = [];
    let heapMb = 0;
    for (let i = 0; i < rounds; i++) {
      const ctx = await browser.newContext({
        viewport: { width: 1440, height: 900 },
      });
      const page = await ctx.newPage();
      const shown = () =>
        page.getByText(text).first().waitFor({ timeout: 30000 });
      let t = Date.now();
      await page.goto(`${origin}${path}#token=${token}`);
      await shown();
      cold.push(Date.now() - t);
      t = Date.now();
      await page.reload();
      await shown();
      warm.push(Date.now() - t);
      const cdp = await ctx.newCDPSession(page);
      await cdp.send("HeapProfiler.collectGarbage");
      heapMb =
        Math.round((await cdp.send("Runtime.getHeapUsage")).usedSize / 1e5) /
        10;
      await ctx.close();
    }
    return { coldMs: median(cold), warmMs: median(warm), heapMb };
  }
  out.studio.openDesign = await open("/", /models/);
  out.studio.openData = await open("/data", /Tables ·/);

  // From a click on a tab to what it shows.
  const page = await browser.newPage({
    viewport: { width: 1440, height: 900 },
  });
  await page.goto(`${origin}/#token=${token}`);
  await page
    .getByText(/models/)
    .first()
    .waitFor();
  const tabs = [
    ["Data", /Tables ·/],
    ["Access", /Playground|Roles/],
    ["UI", /Screens|screens/],
    ["Run", /Run the app|Running/],
    ["Design", /models/],
  ];

  const switches = [];
  const slowest = {};
  for (let i = 0; i < rounds; i++)
    for (const [tab, text] of tabs) {
      await page.evaluate(untilShown, text.source);
      await page
        .getByRole("link", { name: new RegExp(`^${tab}\\b`) })
        .first()
        .click();
      const ms = Math.round(await page.evaluate(() => window.shown));
      switches.push(ms);
      slowest[tab] = Math.max(slowest[tab] ?? 0, ms);
    }
  out.studio.tabSwitchMs = {
    median: median(switches),
    worst: Math.max(...switches),
    slowest,
  };
  out.studio.used = await atRest(server.p.pid);

  // The app run, as Run's button starts it, where Docker has an Atom.
  const t = Date.now();
  if (!hasAtom()) {
    console.log("-- no Atom here: the run is not measured");
    out.atom = null;
  } else if (!(await api("/run", { method: "POST", body: "{}" })).ok)
    throw new Error("the app did not start");
  else await measureAtom(t);
  await page.close();
  async function measureAtom(t) {
    let running = null;
    for (let i = 0; i < 240 && !running; i++) {
      const { heard } = await (await api("/run")).json();
      running = heard.state?.running ?? null;
      if (heard.state?.failed)
        throw new Error(`the app did not run: ${heard.state.failed}`);
      if (!running) await sleep(250);
    }
    if (!running) throw new Error("the app did not run in a minute");
    out.atom.startMs = Date.now() - t;
    await sleep(2000);
    const atom = linux && inDocker();
    if (atom) out.atom.rest = await atRest(atom);
    const answers = [];
    for (let i = 0; i < 50; i++) {
      const t = performance.now();
      await (await fetch(`${running}/health/ready`)).arrayBuffer();
      answers.push(performance.now() - t);
    }
    out.atom.healthMs = Math.round(median(answers) * 100) / 100;
    await page
      .getByRole("link", { name: /^Run\b/ })
      .first()
      .click();
    await page.getByText("Sign in as").first().waitFor({ timeout: 60000 });
    const consoleLink = await page
      .getByRole("link", { name: /^Console/ })
      .first()
      .getAttribute("href");
    if (consoleLink) {
      const ctx = await browser.newContext({
        viewport: { width: 1440, height: 900 },
      });
      const c = await ctx.newPage();
      const t = Date.now();
      await c.goto(consoleLink);
      await c
        .getByRole("button", { name: "Sign In" })
        .waitFor({ timeout: 30000 });
      out.atom.consoleSignInPageMs = Date.now() - t;
      await ctx.close();
    }
  }
} finally {
  await browser.close();
  server.p.kill("SIGTERM");
  await new Promise((r) => server.p.on("exit", r));
  rmSync(scratch, { recursive: true, force: true });
}

// Each number against its budget: where it is over, the run fails.
let over = 0;
const walk = (got, limit, at) => {
  for (const [k, v] of Object.entries(limit)) {
    const name = `${at}${k}`;
    if (typeof v === "object") walk(got?.[k], v, `${name}.`);
    else if (got?.[k] === undefined)
      console.log(`-- ${name}: not measured here`);
    else if (got[k] > v) {
      over++;
      console.log(`OVER ${name}: ${got[k]} > ${v}`);
    } else console.log(`ok ${name}: ${got[k]} ≤ ${v}`);
  }
};
walk(out, budget, "");
if (process.env.BENCH_OUT)
  writeFileSync(process.env.BENCH_OUT, `${JSON.stringify(out, null, 2)}\n`);
console.log(JSON.stringify(out));
console.log(over ? `${over} over budget` : "all within budget");
process.exit(over ? 1 : 0);
