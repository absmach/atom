# Shared core: Atom, Studio, and later Atomic

> Historical document, finished. See the [current roadmap](../MASTER-PLAN.md) for priorities and what is left.

21 December 2026 · starts from `ac63060` on `v2`

**Goal.** Atom and Studio use the same policy engine, database explorer,
access playground and UI parts. Studio moves from GPUI to Tauri. An agent
harness runs OpenCode, Pi, Claude Code and Codex the same way, and works
without a window, so that Atomic can run it later.

**Decided.** React for Studio, no Svelte. Atomic stays on Phoenix. Atom serves
its own UI, without a Next.js server. Current Atomic apps need no migration.

**Not in this plan.** Templates, any change to Atomic,
Clara or Airlock, conditional writes (M72). Atomic's repository is private and
this one is public, so no Atomic source is copied here. The harness is written
new.

## Shape

```text
atom/
├── packages/                 pnpm workspace, React, no framework inside
│   ├── ui/                   tokens, fonts, base components, code editor theme
│   ├── database/             explorer, SQL editor, record panel
│   ├── access/               playground, matrix, decision trace
│   ├── records/              list, view, create, edit, delete from model metadata
│   └── agent/                conversation, tool steps, check results
├── ui/                       Atom console: Vite + React Router, served at /console/
├── crates/                   Atom
└── proton/
    ├── crates/proton-core    + explore: shared types, SQL and statement rules
    ├── crates/proton-studio  what Studio does (exists)
    ├── crates/proton-server  local HTTP API over proton-studio
    ├── crates/proton-harness agents, turns, checks
    └── apps/studio           React + Tauri shell
```

Rules that keep it shareable:

- A package takes its data through an interface it declares. It never calls
  `fetch`, reads a cookie or imports Tauri. The app supplies the client.
- Atom and `proton-server` answer the database and access calls with the same
  JSON. One conformance test runs against both.
- Whatever Studio can do goes through `proton-server` or the `proton` program.
  The window adds only native dialogs and window handling.

## Working rules while unattended

**Changed on 2026-12-21:** full test suites, documentation, CI and image builds
moved out of phases 3 to 7 into phase 9. Until then a commit has to compile and
pass the tests of what it changed, and a phase its exit test on the real program.

1. **Work order.** Phases run in order. Every commit builds and passes its
   checks alone.
2. **Checks before each commit** stay small while the refactoring moves: format,
   lint, types or a build, and the tests of what was changed.
3. **Checks before each push**, once per phase when it has settled: clippy with
   warnings denied, all unit and integration tests, `check-db-boundary.sh`, API
   contracts and builds, on PostgreSQL and SQLite. Then the phase's exit test on
   the real program, with screenshots in light and dark for anything visible.
4. **Push** to `upstream/v2` after each phase whose exit test passes. If the
   remote moved, rebase my commits when it is clean; otherwise stop pushing and
   keep commits local.
5. **When stuck.** After three different attempts, leave the item out, write it
   in the log below and go on with work that does not depend on it. Never weaken
   or skip a test to pass.
6. **Choices I meet.** Take the simplest option that keeps the rules above, and
   log it with the reason.
7. **Never**: force push, touch `main`, open a pull request, tag or release,
   publish a package, change another repository, make a paid model call, use
   `sudo`, or delete files or databases I did not create.
8. **Disk.** Before a large build, at least 6 GB must be free. Only Cargo's
   `incremental` folders and build output under `target/` and `proton/target/`
   may be cleared.

## Phase 1 · Shared web packages

| # | Commit | Contents |
|---|---|---|
| 1 | Plan the shared core | This file. |
| 2 | Put the web projects in one workspace | `pnpm-workspace.yaml` and one lockfile at the root for `ui`, `packages/*`, `proton/apps/studio`. Docker, CI and Makefile paths. `docs` keeps its own. |
| 3 | Move the base components to a package | `@atom/ui`: tokens, fonts, components, code theme, brand, page header. Link and navigation go through a small adapter, so that no component imports Next.js. |
| 4 | Move the database explorer to a package | `@atom/database` behind `DatabaseClient { tables(), query() }`. SQL helpers and tests move with it. |

**Exit test.** Every console page looks the same as before in light and dark.
View as, insert, edit and paging work. The packages import neither Next.js nor
the console.

## Phase 2 · Atom serves its console

The console calls Atom directly. Atom already sets its own session cookies and
checks the origin of writes, so the ten Next.js API routes go away.

| # | Commit | Contents |
|---|---|---|
| 1 | Load console data in the browser | The four pages and components that fetch on the server do it in the browser. Loading, empty, denied and failed stay distinct. |
| 2 | Run the console on Vite | React Router in place of Next.js; same paths under `/console/`. Sign-in, refresh, sign-out and registration use Atom's `/auth/*`. Dev server proxies to Atom. |
| 3 | Serve the console from Atom | `ATOM_UI_DIR` turns it on at `/console/`, because `/tenants` and `/entities` are already API paths. Fallback to `index.html` only there. Content security policy, `nosniff`, long caching for hashed files, none for `index.html`. Same-origin writes are accepted without listing the origin. |
| 4 | Ship one image | The Atom image holds the console. Compose, `proton run`, CI and `images.yml` drop the second server. |
| 5 | Document and test the console on Atom | Deployment docs, `ui/AGENTS.md`, end-to-end tests against a real Atom. |

**Breaks.** The separate UI image, `ATOM_GRAPHQL_URL`, and console addresses
without `/console/`.

**Exit test.** One Atom process serves the console on both databases. Sign-in,
expiry, refresh, sign-out and a deep link work. A write from another origin is
refused. API paths answer as before, including unknown ones with 404.

## Phase 3 · One explorer, one local server

| # | Commit | Contents |
|---|---|---|
| 1 | Share what the two explorers know | `proton_core::explore`: table, column, page and naming types, catalog SQL, literals, statement rules. No I/O. |
| 2 | Run both explorers on it | `atom-core` keeps its async driver and `proton-cli` its own. Duplicates go. Studio reads as someone else with the same rules Atom uses. |
| 3 | Serve a project over HTTP | `proton-server` and `proton serve <dir>`: project, files, model, checks, matrix, tests, explain, migrations, seeds, run, database, and change events. |
| 4 | Drop the old Studio server and Svelte app | `proton-cli/src/studio.rs`, `apps/studio`, `apps/desktop`. |

`proton-server` listens on `127.0.0.1` only. Each start makes a new token, and
every call needs it. Requests with another `Host` or `Origin` are refused, and
files outside the project cannot be read or written, links included.

**Exit test.** The conformance suite gives the same answers from Atom and
`proton serve`, on PostgreSQL and SQLite. Calls without a token, from another
origin, or with `../` are refused.

## Phase 4 · Studio on Tauri, first half

| # | Commit | Contents |
|---|---|---|
| 1 | Open a project in the new Studio | React app and Tauri shell. Recent projects, new project, window state, tabs. The shell starts `proton-server` in its own process. |
| 2 | Add the Data tab | `@atom/database`, plus migrations, seeds, drift, reset, SQLite or PostgreSQL. |
| 3 | Add the Run tab | Start, stop, log, sign in as a person. |
| 4 | Add agents in a terminal | xterm over a WebSocket: several sessions, resize, stop, restart. Claude Code, Codex, OpenCode and Pi, each with Proton's tools where the agent supports them. |

GPUI Studio stays as it is, with its name and build commands, until the last
commit of phase 9. The new one is `proton-studio-next` until then.

**Exit test and gate.** Open a sample app, look through its tables, add rows,
apply a migration, run it, sign in, and start a terminal agent. Tested as the
real Tauri window on a virtual display, and as a page in Chrome. Closing the
window leaves no process behind. **If the window does not work on Linux, phases 5
to 7 still run in the browser through `proton serve`, and GPUI stays.**

## Phase 5 · Access playground and admin panel

| # | Commit | Contents |
|---|---|---|
| 1 | Answer access questions for any caller | An administrator may ask Atom about another caller and tenant. The answer names the rule. Ordinary callers can still only ask about themselves. Audited. |
| 2 | Add the access playground to Atom | `@atom/access`: caller, tenant, action, record; allow or deny, the deciding rule, readable fields. |
| 3 | Add the Access tab to Studio | The same playground, plus the role matrix, proofs with counterexamples, and tests. Save an answer as a test. |
| 4 | Edit app records in the console | `@atom/records`: forms from model metadata, references as search, only what the caller may change. |
| 5 | Show who can reach a record | Grants and holders on the record's page. |

The edit form sends only changed fields and reloads the record before saving.
It warns if someone changed it meanwhile. M72 is what makes that a guarantee.

**Exit test.** The playground agrees with `/app/list` and with an actual write
for each sample caller, model and action. Records can be created, edited and
deleted in three different sample apps without code for any of them.

## Phase 6 · The rest of Studio

| # | Commit | Contents |
|---|---|---|
| 1 | Add the model graph | Layout from `proton-studio::layout`. Pan, zoom, search, field details. |
| 2 | Edit models and rules | Source editor with Cedar colours and errors in place, model editing, generated SQL. |
| 3 | Add the UI tab | Screens, look, build and browser check, as today. Can be skipped, as today. |
| 4 | Add the next-step guide and docs | New app questions, next step, built-in docs. |

**Exit test.** A written list of everything GPUI Studio does is complete, checked
one by one on a sample app. What is missing is named in the log.

## Phase 7 · Agent harness

| # | Commit | Contents |
|---|---|---|
| 1 | Speak to agents in one language | `proton-harness`: one set of events (text, tool call, file change, question, usage, end, failure). OpenCode first. |
| 2 | Add Pi, Claude Code and Codex | Each in its own adapter. A missing capability is stated, not guessed. |
| 3 | Run a turn and check it | Prompt, agent, Proton's checks, failures sent back, at most three repairs. Limits on time and rounds. A snapshot before each turn, so it can be undone. Access that widened waits for a person. |
| 4 | Run turns without a window | `proton agent run --json`: one event per line, resumable, documented exit codes. Same over `proton-server`. This is what Atomic would call. |
| 5 | Add the conversation to Studio | `@atom/agent`: messages, steps, changed files, check results, stop, undo. The terminal stays. |

**Testing without cost.** The real OpenCode and Pi programs talk to a small fake
model server on this machine. Claude Code and Codex adapters are tested on
recorded or hand-made output, and marked as not tried with a real model. Pi is
installed into a scratch folder, not system-wide.

**Exit test.** From the command line and from Studio, a scripted agent breaks a
rule, the checks catch it, the repair passes, and undo restores every file. Stop
leaves no process behind.

## Phase 8 · Canvas

All screens of the app's UI on one board, live, to look at, point at and change.
One implementation for Studio and Atomic, in three parts that know neither:

- **The board**, `@atom/canvas`: plain TypeScript and a custom element, with a thin
  React wrapper. LiveView mounts the element from a hook. It is given a *host*: the
  screens and their addresses, pictures, notes, edits, and whom to ask. Studio's host
  is `proton-server`; Atomic's would be its own channel and database.
- **The page's half**, a small script in the app's page while it is developed: which
  element is under the pointer, where it is, what it says, and a picture of the page.
  It speaks a versioned message protocol, only with the origin and token it was given.
- **The source's half**, a Vite plugin that marks each element with the file and line it
  was written at, and a Node program that changes text, theme classes and size there.
  It runs where the app's source is: this machine, or Atomic's.

What stays each product's own: storing, revisions, queues, people, permissions.

**Smooth.** One transform moves the board, written once a frame; nothing is measured
while it moves. Only screens in view are live, a few at a time, the rest are pictures;
the selected one is always live. Frames load one or two at a time and are kept, not
reloaded. WebKitGTK is the slowest place it runs, so it is measured there first, and
what is live there is lowered if panning misses frames.

| # | Commit | Contents |
|---|---|---|
| 1 | Put the screens on a board | Pan, zoom, fit; live frames and pictures; as each role, on each device. A Canvas view in the UI tab. |
| 2 | Point at an element | The page's half and the marks. Without marks (a UI not built with Vite) an element is known by selector and text. |
| 3 | Leave notes for the agent | Notes on elements, kept with the project; one or many sent as a turn of the harness, with the source around each; its answer and state on the note. |
| 4 | Change it in place | Text, theme colours, spacing and size, written to the source with no model; undo. What cannot be changed safely becomes a note. |
| 5 | Let a host add comments | Threads with people on elements, shown when the host has them. A sample host without React shows that Atomic can use it. |

Written new, from the design. No source of Atomic's is copied into this repository;
Atomic changes over to the package later, in its own repository.

**Exit test.** On a sample app with a React UI, in Chrome and in Studio's window on
Linux: twelve screens pan and zoom without a missed beat that can be seen (frame times
in the log), a note reaches a scripted agent and is marked done, a text changed in place
is in the source and undone again. The sample host does the same without React.

## Phase 9 · Stabilize

- All unit and integration suites on PostgreSQL and SQLite, clippy with warnings
  denied, web tests, end-to-end tests, screenshots.
- The modules that need Redis, AMQP and an EST client.
- `cancelled_requests` failed once on SQLite ("kind 0 after 180µs"): find out
  whether a transaction can stay open there too, or the test is at fault.
- The Docker image with the console in it, built and run; `make dev`.
- CI workflows, release and installer scripts.
- Documentation of everything phases 3 to 7 changed.
- **Stop here and wait for a review.** When tests and docs are up to date, work
  parks. The whole change gets a thorough review and a cleanup first, and the
  maintainer says when to go on. GPUI Studio is still there until then.
- **Last commit of all, after that review: replace the GPUI Studio.** One commit deletes `apps/gpui`,
  gives the new Studio the name `proton-studio`, and switches the build, install,
  release and CI commands and the docs to it. Only when the feature list of
  phase 6 has nothing missing; until then no earlier commit touches those
  commands.

## What a hosted product cannot use yet

Found on 2026-12-22, and left until one needs it:

- **A model for questions.** `proton_harness::question::ask` takes none, and
  `fast` picks a small one for Claude Code alone. A turn takes one
  (`proton agent run --model`).
- **Going on when an agent stops.** Making the database and starting the app is
  in `proton-server/src/made.rs`, and looks at Studio's own terminals.
- **Several people on one new app.** Its state is one file in the project,
  without an author or a revision: the last to write wins.
- **The pages of the flow.** The steps of a new app, the look, and the canvas's
  search and Annotate bar are React in `proton/apps/studio`.
- **People.** `proton-server` knows one token and one project.

## After this plan

1. One Atomic template end to end on Atom v2, through `proton agent run`.
2. M72 conditional writes, then M73.

## Log

One line per commit, decision, or item left out.

| When | Phase | What |
|---|---|---|
| 2026-12-21 | 1 | GPUI Studio stays as a backup. Deleting it is left for later. |
| 2026-12-21 | 1 | Full test suites run once per phase, before its push, not before each commit. |
| 2026-12-21 | 1 | The workspace and the move of the base components are one commit: neither builds without the other. |
| 2026-12-21 | 1 | Outside the plan: a request cancelled during `BEGIN` left its transaction open on a pooled PostgreSQL connection, and the next request on it failed. Fixed, with a test. |
| 2026-12-21 | 1 | Outside the plan: the deployment contract lacked `ATOM_SQL_CONSOLE_ENABLED`, so its test failed. Added. |
| 2026-12-21 | 1 | Exit test passed: 14 console pages in both themes as before, "View as" works, integration tests pass on both databases. Not run here: the two AMQP modules and EST, which need a broker and an EST client; the cache module ran on PostgreSQL only. |
| 2026-12-21 | 2 | The console is a static app in `ui/`, served by Atom at `/console/`; `/` leads there. Gone: the image `atom-ui`, `ATOM_GRAPHQL_URL`, `ATOM_UI_REGISTRATION_ENABLED`, `ATOM_UI_DEV_PASSWORD`, `ATOM_UI_FORWARD_CLIENT_IP_HEADERS`. |
| 2026-12-21 | 2 | The React Compiler is dropped with Next.js: the simplest setup, and no page needed it. |
| 2026-12-21 | 2 | The console has to be at the root of its address, not under a path prefix. |
| 2026-12-21 | 2 | Outside the plan, found on the way and fixed: the PKI authorities list was always empty, tenant certificates ignored the tenant, failed requests showed sample data, the event catalog lacked `database.query`. |
| 2026-12-21 | 2 | Left as found: password reset, invitation and OAuth links point at console pages that do not exist. |
| 2026-12-21 | 2 | MCP goes on accepting only listed origins, not a page's own address, against DNS rebinding. |
| 2026-12-21 | 2 | Checked: unit tests, integration tests on both databases, web and end-to-end tests. Failing: modules without their service (Redis, AMQP, EST) and `cancelled_requests` on SQLite, see phase 8. The Docker image was not built to its end. |
| 2026-12-21 | 3 | Commits 1 and 2 are one: the shared module without its users would have been dead code. |
| 2026-12-21 | 3 | `proton-server` is a program of its own and `proton serve` starts it: a crate the `proton` program is part of cannot depend on what depends on it. |
| 2026-12-21 | 3 | One server serves one project. The window starts another to open another, so no call can point a server at a folder. |
| 2026-12-21 | 3 | Exit test passed: `proton/conformance/explorer.mjs` asks both 139 questions, 700 rows of them as other callers, on PostgreSQL and SQLite, and every answer is the same. Calls without a token, from another origin or host, with `..` or through a link are refused. |
| 2026-12-21 | 4 | GPUI Studio and its build commands stay untouched to the very end; one commit then removes it and switches the commands, for a cleaner history. Phase 6 has no such commit any more. |
| 2026-12-21 | 4 | Phase 8 parks after tests and docs for a thorough review and cleanup; the GPUI Studio goes only after it. |
| 2026-12-21 | 4 | "Its own process" became a server in the shell's process, one for each window: nothing to find, start or leave behind. The pages get none of Tauri's commands. |
| 2026-12-21 | 4 | With no project given and none opened before, Studio asks for a folder with the system's dialog instead of a start page. |
| 2026-12-21 | 4 | OpenCode gets Proton's tools through `OPENCODE_CONFIG_CONTENT` and a server of its own (`--standalone`), Pi through an extension file for the run. Both were seen to connect. Nothing is written to their settings. |
| 2026-12-21 | 4 | Left for phase 6: a request to the agent from other tabs, and the questions for a new app. |
| 2026-12-21 | 4 | Exit test passed on Linux, WebKitGTK under i3 on a virtual display: tables, a run, a terminal agent, and closing leaves no process. In Chrome, on PostgreSQL and SQLite: rows added, a run, sign-in to the console; a migration applied on PostgreSQL. All four agents started; none was asked anything. |
| 2026-12-21 | 5 | One statement answers for a record: every action with each step of its rule, and every field. `POST /database/access` asks it for any caller (administrators, audited), `POST /app/access` for oneself, and Studio's server gives the same on the project's database. |
| 2026-12-21 | 5 | "Save as a test" needs the record in the test data: a tests file with `seeds = true` has the seeds' records. The answer there must be the database's, or nothing is saved. |
| 2026-12-21 | 5 | The tenant switcher offers the caller's own tenant where the app's rules do not let its members read it. Without this they could not reach app data at all. |
| 2026-12-21 | 5 | Deleting a record that others refer to is a 409 that says so, no longer a 400 "invalid reference". |
| 2026-12-21 | 5 | Not done: making a grant in the console, and adding members to a set field. Both work through the API. |
| 2026-12-21 | 5 | Exit test passed: 250 records of three sample apps (shop on SQLite, Clara and Magistrala), for each of 13 sample callers' reads, updates and deletes: the playground agreed with `/app/list` and with the write itself. A record made, changed and deleted in each through the same calls as the page's. The shop and Clara had no delete rule, so scratch copies got one. |
| 2026-12-21 | 6 | One commit more than planned: small things the old Studio had were added after the list below was made. `ui/Dockerfile`, which built the Next.js console and was used by nothing, is gone. |
| 2026-12-21 | 6 | The guide is drawn by `react-markdown` in `@atom/ui`, for the agent's answers in phase 7 as well. It loads no pictures and shows HTML as text. |
| 2026-12-21 | 6 | What the old Studio does, and the new one does too. Design: graph with built-in and generated models, fit, arrange, zoom; models, fields and indexes; source with errors; generated Cedar and SQL. Data: tables, filters, SQL, added rows, migrations (write, finish, discard, squash, review), seeds, index advice, reset, the database's address. Access: who may, roles, proofs, tests, why, save as a test. UI: screens, look, build, browser check, skip. Run: start, stop, log, console signed in. Agents: start, continue, several at once, requests from every tab. New app from questions or documents, next step, guide. |
| 2026-12-21 | 6 | Not in the new Studio: a look at a database server of your own, agents in a window of their own, swapping two panels, showing only the proofs with one result. An agent at work no longer locks the source; a file that changed under a draft is pointed out instead. A generated statement is copied with sample values, not loaded into the SQL editor. |
| 2026-12-21 | 6 | Exit test: the UI tab, guide, new app and migrations were driven in Chrome on the SQLite shop and an empty folder; the graph and source, tables and runs on the PostgreSQL shop as well. The rest of the list was checked against the code. Agents were stand-ins that print what they are given. Not tried: building an app's UI with a real agent, and so the browser check from the new Studio and its pictures. |
| 2026-12-21 | 6 | Canvas added as phase 8, on request; stabilizing is phase 9, and the review comes after it, as before. In entries above, "phase 8" means what is now phase 9. |
| 2026-12-21 | 7 | The harness knows nothing of Proton: whoever uses it brings the checks and the agent's tools. Changed files are found by comparing the folder, so a change by a command shows too. `.proton/turns` keeps the last 50 turns, with the files before each, and stays out of git. |
| 2026-12-21 | 7 | Only what did not fail before a turn goes back to the agent. A person must agree when access got wider, or when an access test or property is gone or changed; no other turn begins before that. |
| 2026-12-21 | 7 | Better than planned: Claude Code and Codex, too, ran as the real programs, against a stand-in for a model on this machine with an empty home folder, so no credential was used. None was tried with a real model. |
| 2026-12-21 | 7 | What holds an agent back differs, and is said before the first turn: Codex has a sandbox, Claude Code refuses commands it would ask about, OpenCode follows its own settings, Pi runs anything. |
| 2026-12-21 | 7 | Requests from other tabs go to the conversation, or to a terminal when that is what the pane shows. |
| 2026-12-22 | 5, 7 | The conversation and `@atom/agent` are gone from Studio: its pane has the agents' terminals alone. `proton agent run` keeps the checked turns. |
| 2026-12-21 | 7 | Not undone by a turn: rows in the database, and files in `.git`, `.proton`, `.agents`, `node_modules` and other folders that tools fill. Not made: a view of what changed inside a file. On Windows, stopping an agent was not tried. |
| 2026-12-21 | 7 | Exit test passed: all four agents from the command line, OpenCode and Pi from Studio. An access rule broken by the agent was caught by an access test, sent back and repaired; undo left every file as it was; stopping, and closing Studio, left no process. |
| 2026-12-22 | 8 | `@atom/canvas` holds what Proton and Atomic share: the board (`<atom-canvas>`, plain DOM, with a thin React wrapper), the page's half (`page.js`, a versioned message protocol with a token), the source editor (`source.js`, run in Node) and comments behind a `Host` (`<atom-canvas-comments>`). `packages/canvas/sample` is a host without React, the shape of a LiveView hook. |
| 2026-12-22 | 8 | A second gateway on 127.0.0.1 serves the UI to the canvas: Atom's cookies renamed, so the console stays signed in; the page's half injected; each JSX element marked through React's development runtime, so the app needs no change. One person is signed in per board. |
| 2026-12-22 | 8 | Frame times, by `?bench` in the sample host. 11 live screens: Chrome none slow; WebKitGTK pans with none, zooms with 1 slow frame in 120, at worst 21 ms. 100 screens: Chrome none; WebKitGTK pans with none, zooms with 6 in 120 (at worst 27 ms), and 6 in 300 slow while frames load across the board. |
| 2026-12-22 | 8 | Not done: theme, spacing and size are changed through classes only; no picture is taken of a screen whose frame goes, so it is blank until it loads again or a check has a picture. Measured in MiniBrowser, WebKitGTK as the Studio window uses it, not in the window itself, which cannot be driven here. |
| 2026-12-22 | 8 | Exit test passed: a dozen screens pan and zoom smoothly in Chrome and WebKitGTK; a note reached a scripted agent, was done and marked so; a text and a class were changed in place and undone to the same file; the sample host showed the screens and kept comments without React. |
| 2026-12-22 | 9 | Passed here: lint, types, 118 web tests, the console and Studio built, the docs site built; root fmt and clippy with warnings denied; Proton's fmt, clippy with warnings denied, every test of its workspace and its 9 ignored ones (PostgreSQL in Docker, a browser). |
| 2026-12-22 | 9 | Atom's suites, cut short when asked: 41 binaries on PostgreSQL and 47 on SQLite passed, `cancelled_requests` among them on both. `m41_pki_est` failed on both only for want of the EST client, since built (`go install github.com/globalsign/est/cmd/estclient@v1.0.7`) but not run. Not run: the rest of the binaries, AMQP (m27, m28), PKCS#11 (m42, no SoftHSM here), the PKI smoke test, `pnpm e2e`, and why `cancelled_requests` failed once on SQLite. |
| 2026-12-22 | 9 | The release archive has `proton-server` and `proton-studio-next` with its pages; built here without bundled Z3, installed, served its pages, refused a call without the token, and uninstalled. `proton serve` left its server running when stopped: it now becomes it. The console's image installed only two of the workspace's packages; its console stage built here, the whole image was not built. CI has a job for Proton's workspace, not yet run on GitHub. |
| 2026-12-22 | 9 | Parked for review, as planned. GPUI Studio is still there; the last commit, replacing it, waits for the go. |
| 2026-12-22 | 9 | Proton Studio is called Atom Studio: it designs, builds and runs an app on Atom, and Proton is the compiler, prover and command in it. The program is `atom-studio`, and `install.sh` removes the old one. Entries above keep the old name. |
