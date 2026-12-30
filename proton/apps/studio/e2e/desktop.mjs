// Atom Studio's own window, driven through WebDriver: tauri-driver and
// WebKitWebDriver, which exist on Linux only. It opens on a copy of a
// project, each tab shows itself, an agent's terminal pops out into a window
// of its own and comes back, another project takes the place of the first,
// and closing the window ends what it started.
// With --bench, also what the window costs and how quick it is, held to the
// "desktop" part of e2e/bench-budget.json.
//
//   xvfb-run node e2e/desktop.mjs <atom-studio> <project> [--bench out.json]
//
// tauri-driver is found on PATH, and finds WebKitWebDriver there; the pages
// are Studio's `dist`, built first, unless the program has them built in.

import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import {
  appendFileSync,
  chmodSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const bench = args.includes("--bench")
  ? (args.splice(args.indexOf("--bench"), 2)[1] ?? "desktop-bench.json")
  : null;
const [studio, example] = args;
if (!studio || !example) {
  console.error(
    "usage: node e2e/desktop.mjs <atom-studio> <project> [--bench out.json]",
  );
  process.exit(2);
}
const here = dirname(fileURLToPath(import.meta.url));
const scratch = mkdtempSync(join(tmpdir(), "studio-desktop-"));
const dir = join(scratch, "project");
cpSync(example, dir, {
  recursive: true,
  filter: (f) => !/node_modules|[/\\]\.proton[/\\]/.test(f),
});
// On SQLite, which needs nothing else to run.
const toml = join(dir, "proton.toml");
if (!/^database\s*=/m.test(readFileSync(toml, "utf8")))
  appendFileSync(toml, '\ndatabase = "sqlite"\n');
// Stand-ins for the agents Studio starts in terminals, as in studio.mjs.
const agents = join(scratch, "bin");
mkdirSync(agents);
for (const name of ["claude", "codex", "opencode", "pi"]) {
  const file = join(agents, name);
  writeFileSync(file, "#!/bin/sh\necho 'stand-in agent ready'\nexec cat\n");
  chmodSync(file, 0o755);
}
// Another project, opened before.
const other = join(scratch, "other");
cpSync(dir, other, { recursive: true });
const home = join(scratch, "home");
mkdirSync(join(home, ".config/proton"), { recursive: true });
writeFileSync(join(home, ".config/proton/studio-recent"), `${other}\n`);
const env = {
  ...process.env,
  HOME: home,
  ATOM_UPDATE_CHECK: "off",
  XDG_CONFIG_HOME: join(home, ".config"),
  PATH: `${agents}:${process.env.PATH}`,
  ATOM_STUDIO_DIR: resolve(here, "../dist"),
};

let failed = 0;
const check = (what, ok, more = "") => {
  if (!ok) failed++;
  console.log(
    `${ok ? "ok" : "FAILED"}: ${what}${ok || !more ? "" : ` (${more})`}`,
  );
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];

// ---- WebDriver, as the W3C protocol has it ----

const PORT = 4444;
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
let session = "";

async function wd(method, path, body) {
  const url = `http://127.0.0.1:${PORT}${path.replace(":s", session)}`;
  const r = await fetch(url, {
    method,
    headers: body ? { "content-type": "application/json" } : {},
    body: body ? JSON.stringify(body) : undefined,
  });
  const { value } = await r.json();
  if (!r.ok)
    throw new Error(`${method} ${path}: ${value?.message ?? r.status}`);
  return value;
}

/** Run `fn` in the window with `args`; what it returns, or resolves to. */
const run = (fn, ...args) =>
  wd("POST", "/session/:s/execute/async", {
    script: `const done = arguments[arguments.length - 1];
      Promise.resolve((${fn}).apply(null, Array.from(arguments).slice(0, -1)))
        .then(done, (e) => done({ thrown: String(e) }));`,
    args,
  });

/** Wait until `fn` gives something; that. */
async function until(what, fn, args = [], ms = 20_000) {
  const end = Date.now() + ms;
  for (;;) {
    const got = await run(fn, ...args).catch(() => null);
    if (got && !got.thrown) return got;
    if (Date.now() > end) throw new Error(`waited for ${what}`);
    await sleep(150);
  }
}

/** The first element of `selector` whose name or text matches `pattern`,
 * as WebDriver refers to it. */
const element = (what, selector, pattern, within = "body") =>
  until(
    what,
    (selector, source, within) => {
      const re = new RegExp(source);
      const root = document.querySelector(within);
      for (const el of root?.querySelectorAll(selector) ?? [])
        if (
          re.test(el.getAttribute("aria-label") ?? "") ||
          re.test(el.textContent?.trim() ?? "")
        )
          return el;
      return null;
    },
    [selector, pattern.source, within],
  );

/** A click as a person makes it: windows it opens are let open. */
async function click(what, selector, pattern, within) {
  const el = await element(what, selector, pattern, within);
  await wd("POST", `/session/:s/element/${el[ELEMENT]}/click`, {});
}

const shows = (text, within = "body") =>
  until(
    `"${text}"`,
    (text, within) =>
      document.querySelector(within)?.innerText.includes(text) || null,
    [text, within],
  );

// ---- The program and what it costs ----

const linux = process.platform === "linux";
const TICK_MS = linux ? 1000 / Number(execFileSync("getconf", ["CLK_TCK"])) : 0;

/** The pids of `pid` and all it started. */
function tree(pid) {
  const children = new Map();
  for (const p of readdirSync("/proc").filter((p) => /^\d+$/.test(p))) {
    try {
      const stat = readFileSync(`/proc/${p}/stat`, "utf8");
      const parent = stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1];
      children.set(parent, [...(children.get(parent) ?? []), p]);
    } catch {}
  }
  const all = [];
  const visit = (p) => {
    all.push(p);
    for (const c of children.get(p) ?? []) visit(c);
  };
  visit(String(pid));
  return all;
}

/** Memory (MB), threads and CPU so far (ms) of the program and what it
 * started: its web views among them. */
function usage(pid) {
  let kb = 0;
  let threads = 0;
  let ticks = 0;
  /** Each process's share, by its name. */
  const each = {};
  for (const p of tree(pid)) {
    try {
      const status = readFileSync(`/proc/${p}/status`, "utf8");
      const field = (k) =>
        Number(new RegExp(`${k}:\\s+(\\d+)`).exec(status)?.[1] ?? 0);
      const stat = readFileSync(`/proc/${p}/stat`, "utf8");
      const [u, s] = stat
        .slice(stat.lastIndexOf(")") + 2)
        .split(" ")
        .slice(11, 13);
      kb += field("VmRSS");
      threads += field("Threads");
      ticks += Number(u) + Number(s);
      const name = /Name:\s+(\S+)/.exec(status)?.[1] ?? p;
      const was = each[name] ?? { mb: 0, cpuMs: 0 };
      each[name] = {
        mb: Math.round((was.mb + field("VmRSS") / 1024) * 10) / 10,
        cpuMs: Math.round(was.cpuMs + (Number(u) + Number(s)) * TICK_MS),
      };
    } catch {}
  }
  return {
    mb: Math.round(kb / 102.4) / 10,
    threads,
    cpuMs: Math.round(ticks * TICK_MS),
    each,
  };
}

/** How long (ms) the program keeps working once nothing is asked of it:
 * until a second passes with under 50 ms of CPU, a minute at most. */
async function settle(pid) {
  const from = Date.now();
  let last = usage(pid).cpuMs;
  while (Date.now() - from < 60_000) {
    await sleep(1000);
    const now = usage(pid).cpuMs;
    if (now - last < 50) break;
    last = now;
  }
  return Date.now() - from;
}

async function atRest(pid, ms = 5000) {
  const before = usage(pid);
  await sleep(ms);
  const after = usage(pid);
  for (const [name, now] of Object.entries(after.each))
    now.idleCpuMs = now.cpuMs - (before.each[name]?.cpuMs ?? 0);
  return { ...after, idleCpuMs: after.cpuMs - before.cpuMs };
}

/** What runs as `pid`, unless it ended: a zombie has. */
function named(pid) {
  try {
    const status = readFileSync(`/proc/${pid}/status`, "utf8");
    if (/^State:\s+Z/m.test(status)) return null;
    const dumps = /^CoreDumping:\s+1/m.test(status);
    const why = dumps ? " crashed, and its memory is being saved" : "";
    return `${/Name:\s+(\S+)/.exec(status)?.[1]} ${pid}${why}`;
  } catch {
    return null;
  }
}

/** Where the threads of `pid` are, for the log of a run that no one can
 * repeat. Another's child is read as root. */
function stacks(pid) {
  const gdb = ["gdb", "-p", pid, "-batch", "-ex", "thread apply all bt 30"];
  if (process.getuid() !== 0) gdb.unshift("sudo", "-n");
  try {
    return execFileSync(gdb[0], gdb.slice(1), {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
      timeout: 60_000,
    });
  } catch (e) {
    return `no stacks: ${e.message.split("\n")[0]}`;
  }
}

/** The pid of the program the driver started. */
function program() {
  const name = studio.split("/").pop().slice(0, 15);
  const found = execFileSync("pgrep", ["-n", "-x", name], { encoding: "utf8" })
    .trim()
    .split("\n")
    .filter(Boolean);
  return Number(found.at(-1));
}

const driver = spawn("tauri-driver", ["--port", String(PORT)], {
  env,
  stdio: ["ignore", "inherit", "pipe"],
});
// WebKit's process of a page may crash as it closes. That fails nothing here,
// but the run says so: all there is to see is a line of the C library's.
let said = "";
driver.stderr.setEncoding("utf8").on("data", (part) => {
  process.stderr.write(part);
  said += part;
});
const numbers = {};
let pid = 0;
try {
  for (let i = 0; ; i++) {
    const up = await fetch(`http://127.0.0.1:${PORT}/status`).catch(() => null);
    if (up) break;
    if (i > 100) throw new Error("tauri-driver did not start");
    await sleep(100);
  }
  const began = Date.now();
  ({ sessionId: session } = await wd("POST", "/session", {
    capabilities: {
      alwaysMatch: {
        "tauri:options": { application: resolve(studio), args: [dir] },
      },
    },
  }));
  pid = program();

  // Opened on the project, with its token: no page asks for one.
  const tab = (name) => new RegExp(`^${name}\\b`);
  await element("Model's tab", "a", tab("Model"));
  numbers.openMs = Date.now() - began;
  check("the window opens on the project", true);
  if (bench) {
    // Once what opening starts is over: the other tabs loaded, the
    // project's checks and proofs made.
    numbers.busyAfterOpenMs = await settle(pid);
    numbers.rest = await atRest(pid);
    // What moves on the page while nothing is asked of it.
    numbers.rest.animations = await run(() =>
      document
        .getAnimations()
        .filter((a) => a.playState === "running")
        .map((a) => {
          const el = a.effect?.target;
          return `${el?.tagName?.toLowerCase()}.${String(el?.className ?? "").slice(0, 60)} ${a.animationName ?? ""}`;
        }),
    );
  }

  const tabs = [
    ["Model", /New model/],
    ["Access", /Who may do what/],
    ["Data", /Tables ·/i],
    ["App", /How should it look|View as/],
  ];
  const switches = [];
  for (let round = 0; round < (bench ? 3 : 1); round++)
    for (const [name, says] of tabs) {
      const from = Date.now();
      await click(`${name}'s tab`, "a", tab(name));
      const seen = await until(
        `${name} to show`,
        (source) => {
          const main = document.querySelector("main");
          return (main && new RegExp(source, "i").test(main.innerText)) || null;
        },
        [says.source],
      ).then(
        () => true,
        () => false,
      );
      switches.push(Date.now() - from);
      if (round === 0) check(`${name} shows itself`, seen);
    }
  numbers.tabSwitchMs = {
    median: median(switches),
    worst: Math.max(...switches),
  };

  // An agent's terminal in a window of its own, and back in the pane.
  await click("Agents", "button", /^Agents$/);
  const pane = 'aside[aria-label="Agents"]';
  // The pane starts no terminal, but has a tab for one that runs.
  await run(() =>
    fetch("/api/terminals", {
      method: "POST",
      headers: {
        authorization: `Bearer ${localStorage.getItem("proton-token")}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ kind: "claude", size: [100, 30] }),
    }).then((r) => r.status),
  );
  await click("the agent's tab", "button[aria-pressed]", /^Claude Code$/, pane);
  await shows("stand-in agent ready", pane);
  const [main] = await wd("GET", "/session/:s/window/handles");
  await click("Pop out", "button", /^Pop out/, pane);
  const popped = await (async () => {
    for (let i = 0; i < 100; i++) {
      const all = await wd("GET", "/session/:s/window/handles");
      const other = all.find((h) => h !== main);
      if (other) return other;
      await sleep(100);
    }
    return null;
  })();
  check("a terminal pops out into a window of its own", !!popped);
  if (popped) {
    await wd("POST", "/session/:s/window", { handle: popped });
    const there = await shows("stand-in agent ready").then(
      () => true,
      () => false,
    );
    const path = await run(() => location.pathname);
    check(
      "the window shows the terminal alone",
      there && /^\/terminal\/\d+$/.test(path),
      path,
    );
    await wd("DELETE", "/session/:s/window");
    await wd("POST", "/session/:s/window", { handle: main });
    const back = await shows("stand-in agent ready", pane).then(
      () => true,
      () => false,
    );
    check("closing its window brings it back to the pane", back);
  }

  if (bench) {
    // The model diagram zoomed with the wheel, a frame at a time.
    await click("Model's tab", "a", tab("Model"));
    await until("the diagram", () =>
      document.querySelector("main svg:has([role=button])"),
    );
    numbers.diagramFrames = await run(
      () =>
        new Promise((done) => {
          const svg = document.querySelector("main svg:has([role=button])");
          const box = svg.getBoundingClientRect();
          const times = [];
          let last = performance.now();
          let n = 0;
          const step = (now) => {
            times.push(now - last);
            last = now;
            svg.dispatchEvent(
              new WheelEvent("wheel", {
                deltaY: n % 40 < 20 ? -40 : 40,
                clientX: box.left + box.width / 2,
                clientY: box.top + box.height / 2,
                bubbles: true,
                cancelable: true,
              }),
            );
            if (++n < 240) requestAnimationFrame(step);
            else {
              const sorted = times.slice(1).sort((a, b) => a - b);
              done({
                frames: sorted.length,
                over20: sorted.filter((t) => t > 20).length,
                p95Ms: Math.round(sorted[Math.floor(sorted.length * 0.95)]),
                worstMs: Math.round(sorted.at(-1)),
              });
            }
          };
          requestAnimationFrame(step);
        }),
    );
    await settle(pid);
    numbers.used = await atRest(pid);
  }

  // Another project in this same window, and what the first one ran ends,
  // once the person says so.
  const agent = () =>
    tree(pid).filter((p) => {
      try {
        return readFileSync(`/proc/${p}/cmdline`, "utf8").startsWith("cat\0");
      } catch {
        return false;
      }
    });
  const before = agent().length;
  // It is at work while it prints, however long the measures above took.
  for (const p of agent()) writeFileSync(`/proc/${p}/fd/1`, "at work\r\n");
  await click("the project's menu", "button", /^project$/);
  await click("the other project", '[role="menuitem"]', /^other · /);
  await click("Leave", '[role="alertdialog"] button', /^Leave$/);
  await element("the other project's menu", "button", /^other$/);
  await element("Model's tab", "a", tab("Model"));
  const handles = await wd("GET", "/session/:s/window/handles");
  check("another project opens in the same window", handles.length === 1);
  for (let i = 0; i < 50 && agent().length; i++) await sleep(100);
  check(
    "what the first project ran has ended",
    before === 1 && agent().length === 0,
    `${before}, then ${agent().length}`,
  );

  // Closing the window ends the program and everything it started.
  const started = tree(pid);
  await wd("DELETE", "/session/:s/window").catch(() => {});
  await wd("DELETE", "/session/:s").catch(() => {});
  session = "";
  let left = [];
  // WebKit ends a page's process by itself, on a busy machine after more than
  // 20 seconds. One that stays is still found.
  for (let i = 0; i < 600; i++) {
    left = started.map(named).filter(Boolean);
    if (left.length === 0) break;
    await sleep(100);
  }
  check(
    "closing the window leaves nothing running",
    left.length === 0,
    left.join(", "),
  );
  if (left.length > 0) {
    for (const l of left) console.log(`${l}:\n${stacks(l.split(" ")[1])}`);
    await sleep(20_000);
    const still = started.map(named).filter(Boolean);
    console.log(`20 s later: ${still.join(", ") || "all ended"}`);
  }
} catch (e) {
  console.log(`FAILED: ${e.message.split("\n")[0]}`);
  failed++;
} finally {
  if (session) await wd("DELETE", "/session/:s").catch(() => {});
  driver.kill("SIGTERM");
  // The last of what it and the window said, which may end after it.
  await Promise.race([once(driver.stderr, "close"), sleep(5000)]);
  driver.stderr.destroy();
  const crash = /^(corrupted|double free|free\(\)|malloc).*/m.exec(said)?.[0];
  if (crash) {
    const note = process.env.GITHUB_ACTIONS ? "::warning::" : "note: ";
    console.log(`${note}a program of the window crashed: ${crash}`);
  }
  rmSync(scratch, { recursive: true, force: true });
}

if (bench) {
  const budget = JSON.parse(
    readFileSync(join(here, "bench-budget.json"), "utf8"),
  ).desktop;
  const over = [];
  const hold = (what, got, most) => {
    if (got != null && most != null && got > most)
      over.push(`${what} ${got} over ${most}`);
  };
  hold("open ms", numbers.openMs, budget?.openMs);
  hold("busy after open ms", numbers.busyAfterOpenMs, budget?.busyAfterOpenMs);
  for (const at of ["rest", "used"])
    for (const k of ["mb", "threads", "idleCpuMs"])
      hold(`${at} ${k}`, numbers[at]?.[k], budget?.[at]?.[k]);
  hold("tab median", numbers.tabSwitchMs?.median, budget?.tabSwitchMs?.median);
  hold("tab worst", numbers.tabSwitchMs?.worst, budget?.tabSwitchMs?.worst);
  hold("diagram p95", numbers.diagramFrames?.p95Ms, budget?.diagramP95Ms);
  writeFileSync(bench, `${JSON.stringify(numbers, null, 2)}\n`);
  console.log(JSON.stringify(numbers, null, 2));
  check("within the budget", over.length === 0, over.join("; "));
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
