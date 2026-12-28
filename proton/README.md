# Proton

Proton compiles Cedar models and policies into migrations and authorized
queries. Atom runs those queries on PostgreSQL or SQLite. Studio and the CLI
use the same compiler to inspect SQL, test fixtures and check properties.

Start with the [product guide](../docs/content/docs/index.mdx) or open
**Guide** in Studio with **F1**. This file covers the tools in detail.
The [v2 roadmap](../product-docs/roadmap/MASTER-PLAN.md) tracks planned work.
[Design notes](docs/design.md) include proposals beyond the current runtime.

## Getting started

You need Rust (`rust-toolchain.toml` pins the version; rustup installs it),
a C compiler and [Z3](#z3). Studio also needs desktop libraries, and the
new Studio WebKitGTK and pnpm, for its pages. On
Ubuntu, install the build dependencies with

```sh
sudo apt install build-essential clang mold pkg-config libz3-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev \
  libwayland-dev libvulkan-dev libfontconfig-dev libfreetype-dev libssl-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev librsvg2-dev
```

The local PostgreSQL sandbox uses Docker. Claude Code or Codex is optional.
Build from the full Atom checkout so Studio can embed the same pages as the
documentation site.

```sh
git clone --branch v2 https://github.com/absmach/atom.git
cd atom
make install
atom-studio proton/examples/projects
```

`make install` builds in release mode and puts `proton` (the CLI),
`proton-server` (behind `proton serve`) and `atom-studio` (the desktop app)
in `~/.local/bin`, with Studio's pages built in, the coding agents' plugin in
`~/.local/share/proton`, Studio's icon and an entry in the desktop's menu
that opens the project you had open last; it says so if `~/.local/bin` is
not on your PATH. `make dist` packs the release archive, and a `.deb` and an
AppImage of Studio with `proton` and `proton-server` inside, into `proton/dist`. A
Studio built without `make` reads its pages from
`apps/studio/dist`, or from the folder `ATOM_STUDIO_DIR` names, and says so
when they are missing or of another Proton. `proton prove proton/examples/projects` runs
the same proofs from the command line.

### Prebuilt, for Linux

The setup of `install.sh` sets a machine up for Proton: it finds the system
and its package manager (apt, dnf, pacman or zypper), installs what Studio's
window needs (WebKitGTK 4.1), Docker, which runs PostgreSQL and Atom, and
Node.js, which agents check an app's own UI with, asking first; then Studio from the
release, and pulls the images of PostgreSQL, Atom and Node.js (`ATOM_IMAGE` and
`PROTON_PG_IMAGE` name others of the first two). It says what is left to do by hand, such as
signing in again to be in Docker's group:

```sh
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh | sh -s -- --setup
```

`--yes` answers its questions. Each `proton-vX.Y.Z` release of
[absmach/atom](https://github.com/absmach/atom/releases) has an archive for
Linux x86_64 with the three programs, Z3 compiled in, and the plugin. It
needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 and later) and
WebKitGTK 4.1, and no Rust or Z3:

```sh
tar xzf proton-X.Y.Z-linux-x86_64.tar.gz
cd proton-X.Y.Z-linux-x86_64
./install.sh                  # into ~/.local, or ./install.sh PREFIX
./install.sh --setup          # with what it needs, as above
./install.sh --uninstall      # remove it again
```

### macOS

Releases are for Linux only for now, and CI does not test macOS. The last with
files for macOS 11 or newer on Apple silicon is `2.0.0-rc.2`: an archive,
`proton-2.0.0-rc.2-macos-aarch64.tar.gz`, which `install.sh` installs as on Linux
(its `--setup` installs Node.js with Homebrew and says where to get Docker
Desktop), and a `.dmg` of Atom Studio's app with `proton` and
`proton-server` inside. The app is signed for no Apple identity: the first
time, open it with **Open** in its menu in Finder. From source, `brew install
z3 pkgconf` and then `make install`, as above; `make dist` makes the
`.dmg`. There is no Atom image for Apple silicon, which running an app needs.

### Z3

Proton proves its checks with Z3 and links the Z3 library installed on your
system, found through pkg-config:

```sh
sudo pacman -S z3                         # Arch
sudo apt install libz3-dev pkg-config     # Debian, Ubuntu
sudo dnf install z3-devel                 # Fedora
brew install z3                           # macOS
pkg-config --modversion z3                # check: prints the version
```

A build that stops with `unable to find library -lz3` has not found it.
On macOS, when pkg-config does not know Z3, point the build at Homebrew's
copy with `export Z3_LIBRARY_PATH_OVERRIDE="$(brew --prefix z3)/lib"`.

To build without a Z3 install, `make install FEATURES=bundled` compiles Z3
from source into the binaries; it needs CMake and a C++ compiler and takes
several minutes.

### With your coding agent

The repository's README says how to give the skills and the MCP server to
[Claude Code, Codex, OpenCode and Pi](../README.md#coding-agents). The
proton-cedar skill teaches the agent the Cedar format and annotations and the
check, prove, fix loop; ask it, for example, to "add a Comment model to this
Proton project with access rules, and prove them". The proton-new-app skill
starts an app: ask for one, and the agent interviews you before it writes
anything. More in [Agents (MCP)](#agents-mcp).

### From the clone

To work from the clone instead of installing, at the root of the repository:

```sh
make studio                                  # debug build, then open Studio on examples/proton-app
make studio PROJECT=proton/examples/fleet    # another project
make test-proton                             # run the tests
make dist                                    # pack a release archive and packages into proton/dist
make clean                                   # remove what the builds made
```

`make install PREFIX=/usr/local` installs somewhere else,
`make install FEATURES=bundled` compiles Z3 in (see [Z3](#z3)), and
`proton/install.sh --uninstall` removes what it installed.

## A project

```text
schema/*.cedarschema  models, tenant and roles (a Cedar schema)
schema/*.cedar        access policies (Cedar)
access.props.cedar    properties to prove (optional)
access.tests.toml     fixtures and expected decisions (optional)
```

```cedar
// schema/app.cedarschema
@tenant
entity Workspace {
  name: String,
  @includes("editor") admin: Role,   // roles are the tenant's Role attributes
  @includes("viewer") editor: Role,
  viewer: Role,
};

entity Status enum ["draft", "active", "archived"];

entity Project in [Workspace] {
  workspace: Workspace,
  owner: User,                          // User is built in
  @through("ProjectMember") members: Set<User>,
  @default("draft") status: Status,
  @type("money") budget?: Long,
};
```

```cedar
// schema/access.cedar
permit (principal, action == Action::"read", resource is Project)
when {
  principal in resource.workspace.viewer ||
  resource.members.contains(principal) ||
  resource.owner == principal
};

permit (principal, action == Action::"update", resource is Project)
when { principal in resource.workspace.editor || resource.owner == principal };

permit (principal, action == Action::"read.budget", resource is Project)
when { principal in resource.workspace.admin };
```

`proton prove` on this finds that an editor can set `owner` to themselves
and keep updating the project after losing the editor role:

```text
✗ refuted writing Project.owner cannot grant update to the writer
    counterexample: caller User#1 · member: true · roles: {"editor", "viewer"} (later only {})
    records:
      Project#0 { owner: 0, status: 'draft', workspace: 0 }
    after the write:
      Project#0 { owner: 1, status: 'draft', workspace: 0 }
    replay through the evaluator: agrees
    replay through Cedar:         agrees
```

What Proton adds to Cedar:

- **Storage annotations.** On attributes: `@type("money")` (or `timestamp`,
  `date`, `duration`, `bigint` on `Long`; `uuid`, `json` on `String`).
  Time a rule can see is Unix seconds, an integer: `timestamp`, `date`,
  `duration`, a grant's `expires_at` and `context.now`, so rules, proofs and
  SQL compare it alike. Atom's own record times (`created_at`, `updated_at`,
  `deleted_at`) are date-times no rule reads. `@created` and `@updated` on a
  `Long` make it a time the runtime sets when the record is made or written
  (a client may not give one), so rules can trust it: `context.now <
  resource.created + 1800`. For working hours a rule reads the clock in the
  tenant's time zone (the tenant's `time_zone`, such as `Europe/Belgrade`;
  UTC without one): `context.weekday` (1 Monday to 7 Sunday),
  `context.hour` and `context.minute`. The runtime works them out with the
  time zone database, daylight saving time included, so rules compare small
  numbers: `context.weekday <= 5 && context.hour >= 9 && context.hour < 17`.
  Also `@length("1,120")`, `@default("draft")`, `@unique`, `@search` (a list's
  search looks through it; `@search("unless sealed")` skips records whose
  Bool field `sealed` is true), `@column("...")`,
  `@through("JoinModel")`. On entities: `@table("...")`,
  `@indexes("status; workspace, status")`, `@materialize` (see
  [Lists, indexes and the database](#lists-indexes-and-the-database)),
  `@skip_<property>("reason")`.
- **Tenant and roles.** The `@tenant` entity is the isolation boundary; an
  entity `in [Workspace]` lives inside it. Roles are `Role` attributes of the
  tenant, so `principal in resource.workspace.editor` holds for editors and
  admins of that record's workspace.
- **Actions are generated.** Every model has `read`, `create`, `update` and
  `delete`; a policy on `read.<field>` or `update.<field>` adds a field
  action, checked after the record action. Do not declare actions.
- **Built-in models.** `User`, `Device`, `Product` and `Membership` exist
  already; declaring one with new attributes extends it.
- **Every policy names its model** with `resource is <Model>`.

Cedar's strict validator still applies: optional attributes need
`resource has f && ...`, and enum values are written `Status::"archived"`.

Properties are Cedar policies too, tagged with what must hold:

```cedar
// access.props.cedar
@never("viewers never delete projects")
@as("viewer")
permit (principal, action == Action::"delete", resource is Project);

@always("archived projects change only through admins")
permit (principal, action == Action::"update", resource is Project)
when { resource.status != Status::"archived" || principal in resource.workspace.admin };
```

`@never`: no allowed request matches the policy. `@always`: every allowed
request on that action meets the `when` condition. `@as("role")` fixes the
caller's role (`"member"` for a member with none).

## Commands

| Command | What it does |
|---|---|
| `proton check [dir]` | compile the schema, report problems with codes and hints; `--migrations` also checks the migration files for drift from Cedar |
| `proton prove [dir]` | built-in and declared properties; `-v` shows decision traces, `--smt` the solver queries |
| `proton matrix [dir]` | who can do what, per role, decided by the solver |
| `proton diff old new` | which requests gain or lose access between two versions |
| `proton test [dir] --sql` | run test cases through Cedar, the evaluator and the generated SQL on SQLite, and check every model's list query against the evaluator, and the `[[list]]` cases (the ids a caller finds, with search words and filters) against the list query; `--pg` on Postgres, list cases included (a local Docker container, or `--pg-url`), also through row-level security and the materialized access tables. Tables come from the migration files when there are any |
| `proton explain [dir] --caller user:12 --tenant 1 --model Project --id 100 --action read` | the deciding Cedar policy and the evaluator's trace |
| `proton cedar [dir] [--out dir]` | the effective Cedar schema (with generated actions and roles) and the policy set, for another Cedar engine: it refuses everything until `context.admitted` says the tenant was checked |
| `proton sql [dir] --dialect sqlite --as editor` | tables and row filters |
| `proton migrate [dir] --dialect postgres --name "add notes"` | write the table changes since the last migration to `migrations/<dialect>/`; `--check` lists pending changes and files changed by hand; `--draft` writes one that follows the model until `--finish` or `--discard`; `--squash` replaces the files with one; `--concurrent-indexes` builds indexes on existing tables without blocking writes (Postgres) |
| `proton run [dir]` | run the app: Atom on a database of its own, and Atom's console; starts again when the project changes |
| `proton deploy [dir]` | write `deploy/`: Docker Compose with PostgreSQL, Atom on the project and the UI behind Caddy ([Deploy the app](#deploy-the-app)) |
| `proton ui plan [dir]` | suggest the screens of the app's UI from the models and the access rules, and write them to `ui/screens.toml` for you to change |
| `proton ui check [dir]` | check `ui/screens.toml`: actions offered to roles that may never do them, fields a role cannot see, forms missing a required field; notes say what the rules allow that no screen is for |
| `proton ui prepare [dir]` | write what an agent needs to build the UI: `ui/AGENTS.md` and `ui/app.openapi.json` ([Build the UI](#build-the-ui)) |
| `proton client [dir] [--check]` | write the app's typed clients in TypeScript and Go to the files `[clients]` in `proton.toml` names; `check` and `run` do it too. `--check` fails when one is out of date |
| `proton openapi [dir] [--server <url>]` | that API as JSON, with what a server of your own asks about others, for an app without a UI here |
| `proton ui test [dir]` | open each screen in a browser as a seeded person of each role and compare it with the plan and the rules; `--screen <id>` for one |
| `proton seeds [dir]` | check the sample data in `seeds/NNNN_name.toml` (fixtures, as a tests file has them) against the schema, and count the records; `--sql <dialect>` prints the SQL that loads it |
| `proton db reset [dir]` | wipe the project's development database, which the app runs on, apply every migration and load every seed file; the old one stays when a file fails |
| `proton list [dir] --model Project --filter "budget > 1000" --sort=-budget --join workspace` | the list query for a model: readable records, hidden fields NULL, filters and sorts only on readable values (a filter may follow references and sets, `--filter "workspace.plan = 'team'"`, `--filter "members = 12"`, through records the caller may read), keyset paging, joined records under their own rule |
| `proton advise [dir]` | the indexes the access rules lean on that the schema does not declare yet, and whether one on the field alone is there already; conditions that many `permit`s of a model repeat, with the one `forbid` that says each |
| `proton rls [dir] [--to <login>]` | the Postgres row-level security script; on Atom, what that login may read |
| `proton materialize [dir] --dialect postgres` | the access tables of the `@materialize` models, with their triggers |
| `proton ir [dir]` | the compiled Schema IR as JSON |
| `proton mcp [dir]` | the tools below for coding agents, over MCP (stdio) |

Most commands take `--json`.

## Screens

`proton ui plan` works out which screens an app needs: a list and a page per
model, forms for whoever may create or change it, and "My orders" for a role
that reads only its own. Records kept on another one's page, such as an
order's lines, get no screens of their own. It writes the screens to
`ui/screens.toml`, which says who opens each one, what it shows and what it
offers, not how it is built, so any agent or framework can build from it:

```toml
[[screen]]
id = "my-orders"
title = "My orders"
kind = "list"                        # list, detail, create or edit
model = "Order"
roles = ["customer"]
fields = ["status", "total"]
actions = { "create" = ["customer"] }

[[screen]]
id = "new-order"
title = "New order"
kind = "create"
model = "Order"
roles = ["customer"]
fields = ["total"]
preset = { "customer" = "caller" }   # set without asking: caller, now or a value
```

Roles are the app's own, and `member`, which is everyone in the tenant with a
role or without. Besides `create`, `update`, `delete` and the app's own
actions, `actions` has `search` on a list, and on a record's page `share`
(where Atom can grant access to the model) and the sets people are added to,
such as a project's `members`.

`only` names the roles that see a field others do not
(`only = { "budget" = ["admin"] }`), and `parts` the models listed on a
record's page. Change the file as you like and run `proton ui check`: it fails
when a screen cannot work under the rules. Who may do an app's own actions
(`publish`) is not checked yet.

## Build the UI

Proton does not write the UI and does not mind what it is built with. It
gives whoever writes it, a person or any coding agent, a fixed frame, and
checks the result in a browser:

1. `proton ui plan`, then change `ui/screens.toml`.
2. Say how it should look and what it is built with in `ui/ui.toml`, or in
   Studio's UI tab:

   ```toml
   technology = "React, Vite and TypeScript"  # or anything else
   style = "Calm"
   color = "#0f766e"                          # and accent, background, text
   layout = "Sidebar"                         # and font
   device = "desktop"                         # or phone: designed for first
   notes = ""
   # Filled in by whoever builds it, run in ui/:
   install = "npm install"
   dev = "npm run dev"                        # serves on $PORT
   check = "npm run check"
   build = "npm run build"
   ```
3. `proton ui prepare` writes `ui/app.openapi.json`, the app's API with its
   own models, for a typed client in any language, and `ui/AGENTS.md`: what
   you asked for when the app was made in Studio, the screens and their
   addresses, how records are shared, how to sign in, what each role reaches,
   what good design means here, and how the work is checked. The theme's main
   values have the same names in every app (`--look-primary`, `--look-radius`
   and so on), so that Studio can change them. The screens are the least the
   UI must have, not its design. Only the part between its
   markers is rewritten.
   Run it again when the models or the screens change.
4. Have the agent build it.
5. `proton ui test` opens every screen, without a window, as a seeded person
   of each role, and as one it is not for. It finds missing and surplus fields
   and actions, buttons Atom would refuse, errors on the page, inputs without
   a label, pages too wide for a phone, and a sign-in token kept where scripts
   read it. It also signs in through the form, and checks that the person
   stays signed in when the session's token runs out. The pictures are in
   `.proton/ui/`. It needs Chrome, Chromium or Edge (`PROTON_BROWSER` names
   another program), and seeds with someone in each role. It does not send
   the app's forms: that is for the UI's own tests.

The check knows a page by marks on its elements, the same in any technology:
`data-screen`, `data-field`, `data-action` and `data-part`. A UI needs a rule
that lets people read their tenant, to learn where they are and their roles.

`proton run` serves the UI and Atom at one address, with Atom under `/atom/`,
so signing in is Atom's own HttpOnly cookies: one for the session, and one that
renews it (`POST /atom/auth/refresh`, with `ATOM_REFRESH_TOKENS_ENABLED=true`, as
`proton run` sets it; set it in production too). In production any web server does
the same, and `ATOM_PUBLIC_BASE_URL` (or `ATOM_CORS_ALLOWED_ORIGINS`) is that
address:

```nginx
location /atom/ { proxy_pass http://atom:8080/; proxy_set_header Host $host; }
location /      { root /srv/ui; try_files $uri /index.html; }
```

The UI only hides what Atom would refuse anyway: Atom checks every request.

### The canvas

While `proton run` serves the UI, Studio's **UI → Canvas** shows every screen
of a role on one board, signed in as a seeded person with that role, each on a
record of their own. The board pans and zooms like a drawing tool: the wheel or
a drag moves it, a pinch or Ctrl and the wheel zooms, space and a drag moves it
in any mode, a double click fits one screen. **Play** works the chosen screen as
its person would.

**Point** shows where an element is written: the file, the line and the code
around it. From there, leave a note for the agent, or change the element's text
and classes in place: they show at once, and **Save** writes them into the
source, with **Undo** after. Text and classes that code works out are refused,
with why. **Structure** changes what the element is made of, written at once
and undone the same way: **Duplicate** (Ctrl+D) puts a copy right after it,
**Group** (Ctrl+G) puts it in a box of its own, **Insert** adds text, a
heading, a button or a box after it or inside it, **Copy** and **Paste**
(Ctrl+C, Ctrl+V) put it after another element, and **Remove** (Delete) takes
it away. A paste is refused where the file lacks its components or it reads
values of its component's code, and an element that code makes, such as one
of a list, is grouped but not copied or removed beside itself. Notes are kept
in `.proton/canvas/notes.json`; **Send to the agent**
asks for all of them, and the agent marks each done (`ui_note_done`).

The canvas finds elements by marks React's development build gives each one,
so the app needs no change for it. Its frames come from a second address on
`127.0.0.1` with Atom's cookies renamed, so that signing in there signs nobody
out of the console. At most a dozen screens are live at once; the others show
what the last `proton ui test` saw of them.

## Agent turns

`proton agent` has a coding agent work on the project without a window, checks
what it did and can undo it. It drives OpenCode, Pi, Claude Code or Codex,
each with Proton's tools where the agent takes them.

```sh
proton agent run "Let support staff see every order" --agent opencode --json
proton agent run --continue "And close coupons again"    # the same conversation
proton agent turns                                       # the newest first
proton agent undo                                        # the last turn, every file
proton agent accept                                      # agree to a turn that waits
proton agent recover                                     # what an interrupted turn left
```

A turn first checks the project as it is. When the agent is done, Proton checks
again: compiler diagnostics, refuted proofs, failing access tests and lists, and
migrations that no longer match the model. Only what fails now and did not before
goes back to the agent, at most `--repairs` times (3), all within `--minutes`
(30). A turn that widens access, or removes or changes a test or property, waits
for a person: `accept` or `undo`, and no other turn starts until then. That
holds however the turn ended, failing, stopped or out of time included, since
what it left is checked at the end either way. Access counts the app's own
actions as it does the four, and whatever a new model or a new field allows is
wider than before.

Studio compares in the same way for agents in its terminals and for changes by
hand, with what a person last accepted: a copy in `.proton/accepted/`, made when
Studio first opens the project and moved by **Accept** in Access under Changes,
by `proton agent accept` and by `proton deploy --accept-wider`.

Before the agent starts, every file of the project is kept, apart from `.git`,
`.proton`, `node_modules`, `target` and other folders that tools fill. `undo`
puts them back, newest turn first, and refuses when a file changed since
(`--force` does it all the same). Rows in a database are not undone. The turns
are in `.proton/turns/`, the last 50 of them.

When whoever ran a turn dies at work, the turn reads as interrupted, and what it
left is not known for sure: `undo` refuses it, and no other turn starts until a
person answers for it. `recover` lists every file not as it was before the turn,
with what tells who changed it: the turn said so after a round, a file changed
after the turn's last sign of life, or nothing tells. It changes nothing until
told: `--yes` puts back what is surely the turn's, `--only <path>...` the files
named, `--all` every one; `accept` keeps them all as they are. A recovery keeps
what the files were, and `--again` puts them back. Studio offers to keep them.

With `--json` each event is a line: `started`, `conversation`, `text`, `tool`,
`tool_end`, `question`, `usage`, `failure`, `file`, `checking`, `checked`,
`repair` and `end`, by its `event` field. The exit code says how it ended: 0
done, 1 checks still fail, 2 it could not begin, 3 the agent failed, 4 out of
time, 5 waits for a person, 130 stopped. `proton serve` offers the same turns
over HTTP, which is what Studio uses, with no time limit: a person can stop them.

## Agents (MCP)

`proton mcp [dir]` serves the project to a coding agent over the Model
Context Protocol: `check`, `prove`, `diff`, `matrix`, `explain`, `test`,
`list`, `advise`, `migrate`, `rls`, `materialize` and `cedar`, and `ui_check`,
`ui_prepare` and `ui_test` for the app's UI. `notes`, `model_change`, `theme`,
`database` and `query` do what Studio's pages do, on the same files: an open
Studio shows it at once. `tasks` gives what a person left in Studio for an agent
in a terminal of their own, one at a time, and `task_done` says that it is done. Accepting wider access, undoing a turn and wiping a
database have no tool, as a person decides them. Each call reads the files again,
so the agent sees its own edits.
`prove` returns only what did not prove, each with its counterexample.

[Coding agents](../README.md#coding-agents) has the command that adds it to
each agent. `proton mcp .` serves the folder the agent runs in.

### The plugin

`plugin/` holds the **proton-cedar** skill (how to write and annotate the
Cedar schema, policies, properties and tests, and how to fix what the proofs
refute), the **proton-new-app** skill (the questions that start a new Atom
app, and the rules every one needs), the **proton-operations** skill (code of
the app that runs in Atom, in TypeScript or Rust), the **proton-backend** skill (how a server
of your own asks Atom, and what each of the two keeps) and the MCP server above. Claude Code and
Codex install it from the marketplace at the root of the repository. In Claude
Code it runs `proton` from PATH, or what `PROTON_BIN` names; the others are
given the MCP server by a command of their own.

## Desktop app

Atom Studio is a desktop app on [Tauri](https://tauri.app), made of the same
React pages as Atom's console: `atom-studio [dir]`, or
`make studio PROJECT=proton/examples/fleet`. `proton serve [dir]` opens the same Studio
in a browser on this machine. Either way the pages talk to `proton-server`,
which reads the project with Proton's own crates and tells every window
whenever a file in the folder changes, whoever changed it. It listens on
`127.0.0.1` only, makes a new token at each start, and refuses calls without
it, from another host or origin, or for files outside the project. In a
browser, the address `proton serve` prints carries the token; a page opened
without it, or with an earlier run's, says how to get one and takes the
address pasted, and other tabs of the same address have it too. A window
opened again goes back to where the last was left on the project: its tab, the
canvas's role and which panes show, kept in `.proton/studio.json`. The canvas
begins with every screen in view.

The line under the header says what to do next, and takes you there: fix the
source, then the access rules, then write or apply a migration, then plan the
app's screens and have its UI built, then run the app. **Skip the UI** leaves
the UI out, for an app that needs none of its own or not yet; the project
remembers it in `.proton/ui-skipped`, and **Stop skipping the UI**, on the UI
tab, takes it in again. The dots on the tabs show where something is wrong or
waits.

It has five tabs, and the agent beside them. The guide describes them with
pictures, from [the tour](../docs/content/docs/guide/studio.mdx) on:

- **Design** shows the Cedar sources beside the model graph. The editor
  colours Cedar and completes its keywords, Proton's annotations after `@`,
  and the project's models, fields and roles. The graph marks the tenant, the
  models inside it and the built-in ones, with a legend. Its card also edits
  the model (add, drop or make optional an attribute, add or remove a model),
  rewriting just that declaration in the schema file. **Cedar** shows the
  whole schema and policies Proton makes, with what it adds to yours, and
  **SQL** the tables and queries they become.
- **Data** is where Studio opens once the project has migrations. **Tables**
  shows the development database: the app's tables first, and a table's rows
  under the query that reads them, to change and run with Ctrl+Enter. The
  editor only reads, for 10 seconds at most; a statement that would change the
  project's own database asks first. Rows can be sorted, searched (text, or a
  seed's `#12`) and narrowed (right click a value). A reference reads as the
  name of the record it points at and leads to it. The record picked shows
  under the agent, with the ones that reference it and questions to ask about
  the table. **Add rows** makes up 10, 100 or 1000 that fit the model, writes
  them down as a seed file (`seeds/0003_more_order.toml`) and loads it, with no
  reset. **Columns**, **Indexes** (why there is each, those the rules lack, and
  adding or removing one, which edits `@indexes`) and **History** (the
  migrations that touch it) are tabs of the table. **Migrations** lists the
  files with what the database has applied, the model changes that wait, and
  drift from Cedar, each difference with its migration; pick one to read,
  apply, finish or discard it. **Seeds** lists the seed files, to load, or to
  start over with. **Index advice** covers every table and explains the list
  queries on the database. **Row filters and list queries** shows the SQL the
  policies become for a role and an action, to load into the editor, and
  applies row-level security or builds the access tables. The menu at the
  right switches to the records of `access.tests.toml` (**Test fixtures**) or
  opens the database settings.
- **Access** answers who may do what. **Roles** shows each role's
  answers: yes, no, or only when a condition holds, said in words. **Proofs**
  proves the properties on every change and shows each counterexample.
  **Tests** runs `access.tests.toml` through Cedar, the evaluator and SQLite,
  and checks every list query. **Playground** picks a caller, a tenant and a
  record of the development database, shows every action and field with the
  rules behind it, and saves an answer as a test case if you like.
- **UI** takes the app to [a UI of its own](#build-the-ui). **Look** asks a few
  questions about the app and offers palettes, layouts, fonts, a feel and the
  device it is designed for. Its first line opens the
  list of the [screens](#screens) the rules call for, to leave some out; a
  change is written to `ui/screens.toml`, without any comments you added
  there, and what else a screen shows and offers is changed in that file.
  **Make the UI** hands them to the agent, says of each whether it holds and
  why not, and opens the canvas when all do. A plan that a later change of the
  rules breaks is mended as the UI is made again. Once there is a UI, the tab
  opens on the canvas: **Theme** changes the colors and sizes of the whole app
  in its stylesheet, and leads to **Remake the UI** for the rest. **Check**
  opens the same list beside the screens: it has a browser open each as every
  role, shows what is wrong and the pictures, and has the agent fix it. A rule without which no UI can be made is added with
  **Add this rule**.
- **Run** starts the app and lets you sign in to it as anyone in its database
  ([Run the app](#run-the-app)). The buttons at the right of the header start,
  stop and open it from any page.

The header names the database the project runs on, Postgres or SQLite; click it
for the **Database** dialog, which chooses the kind and writes it to
`proton.toml`. Postgres is a server Studio runs in Docker for you: `postgres:18.4-alpine`, a
service of the project's own Docker Compose project
(`proton-<folder>_<checksum>`), which the run's Atom and UI join. Its volume is
named after the major version. `docker compose -p <project> down -v` removes
all of it. Earlier versions of Proton shared one server between projects;
`docker rm -f proton-studio-postgres-18 && docker volume rm
proton-studio-pgdata-18` removes that one. Under Advanced, the database settings can point at another server too. **Reset
and reseed** there, or beside the open database, starts it over (see
[Development database](#development-database)).

The **Agents** pane runs your own Claude Code, Codex, OpenCode or Pi in the
project folder, with your own settings, skills and plugins, plus Proton's
MCP tools and skills. Each request is a turn, as
[on the command line](#agent-turns): the pane shows what the agent
does, what the checks found and which files changed, with **Undo**, and
**Accept** for what waits for you. What is asked while the agent works waits in
the pane and goes to it once it is done. The next request goes on with the
conversation, unless **New conversation** is pressed. With **My own terminal**
chosen in place of an agent, what is asked anywhere in Studio is left in
`.proton/tasks.json` for an agent that you run yourself, which takes it with the
`tasks` tool. The pane names the agents that are connected: each `proton mcp`
holds a lock in `.proton/` while it runs. Claude Code loads Proton's plugin for that run only;
Codex has no such option, so Studio links Proton's skills into the
project's `.agents/skills` (with a `.gitignore` that keeps the links out of
git). The server can also
run an agent in a terminal (`POST /api/terminals`), which then has a tab in the
pane and a window of its own by **Pop out**; the pane starts none by itself.
While an agent runs, the
source editor is read-only. In a folder with no app yet
(`atom-studio my-new-app` makes the folder), Studio asks what you want to
build, in words or as a specification: PDF, Markdown, Word (.docx) or text
files, copied into `.proton/spec/` with the text of each PDF (by `pdftotext`,
from poppler) and Word file beside it. An agent asks a few questions with
answers to pick, then drafts a plan: what the app keeps, who may do what and
what must never happen. You correct it and choose **Build it**. It is kept in
`.proton/new-app.md`, and the agent writes the app, its tests, migrations and
demo data from it, without a question per file. Studio then starts the app and
asks how its UI should look. Studio has a dark theme and a light one, both in
the logo's violet and coral. The project's name in the header is a menu:
**Open a folder…**, and the projects opened lately. One takes the place of this
project, whose app and agents stop, after a question when one is at work; with
Ctrl or ⌘ held it opens in a window of its own, and this one goes on. Agents reach
Proton's MCP server through the `proton` installed beside Studio.

`make install` and `make studio` are described in
[Getting started](#getting-started).

### Testing Studio

`pnpm test` runs the pages' tests, the canvas's among them, and `cargo test
--workspace` in `proton/` the server's. `cargo test --workspace -- --ignored
--skip bench_` adds those that start PostgreSQL in Docker. Studio in a
browser, against a copy of an example project, after `pnpm --filter
atom-studio-web build` and building `proton` and `proton-server`:

```sh
pnpm --filter atom-studio-web e2e "$PWD/proton/target/debug/proton" "$PWD/examples/proton-app"
```

`pnpm --filter atom-studio-web budget` fails when the first script of the
built pages is over 450 KB or any later part over 500 KB, and `bench`, with
the same arguments as `e2e`, when Studio or the Atom it runs is over the
budget of `e2e/bench-budget.json`: the server's memory, threads and idle CPU
at rest and after use, how long Studio takes to open and to change tabs,
cold and warm, and Atom's start, footprint and answers once the app runs
(on the Atom image Docker has; without one the run is not measured).
`BENCH_OUT=file.json` keeps the numbers.

Studio's own window is driven through WebDriver, on Linux, where
`tauri-driver` (`cargo install tauri-driver --locked`) and WebKitWebDriver
(Ubuntu's `webkitgtk-webdriver`, `webkit2gtk-driver` before 26.04) are on PATH; Arch's WebKitGTK has
no WebKitWebDriver. It opens on a copy of the project, shows each tab, pops a
stand-in agent's terminal out and back, goes to another project and checks that
the first one's agent ended, and that closing the window
leaves nothing running; `--bench` also keeps what the window costs, its web
views included, how long it works after opening, tab changes and the frames
of the model diagram zoomed, within the budget's `desktop` part:

```sh
(cd proton && cargo build -p proton-desktop)
xvfb-run -a dbus-run-session -- node proton/apps/studio/e2e/desktop.mjs "$PWD/proton/target/debug/atom-studio" "$PWD/examples/proton-app" --bench desktop.json
```

The measures are
tests of their own, run by name with `--ignored --nocapture`: `bench_` in the
gateway (answers through the canvas's gateway), the harness (a round of an
agent's turn) and the explorer in `atom-app` (a page of rows as someone
else). The canvas's sample host (`pnpm --filter @atom/canvas sample`) pans and
zooms by itself with `?bench=<address>` and posts its frame times there.

## Migrations

The tables are yours to adjust; the row filters are not. `proton migrate`
(or **Write the migration** in Studio's Data tab, as a draft) writes the table changes
since the last migration as a numbered file in `migrations/postgres/` or
`migrations/sqlite/`, beside `schema.json`, a snapshot of what it generated.
New tables, columns and indexes are written as SQL; anything that can lose
data is written as a `-- review:` comment with the statement commented out. On
SQLite a new key or condition rebuilds the table around its rows, marked for
review too. Atom does not start on a pending migration until
each marker is removed or renamed to `-- reviewed:` after resolving the
change. Adding SQL alone does not clear a marker in newly generated files.
Edit the files by hand or let an agent do it: Proton
marks files changed since it wrote them, the next migration still contains
only what the schema changed, and `proton test --sql` / `--pg` build their
tables from these files, so your edits run against the test cases. Row
filters are generated from the policies on every query and never written to
a migration: they are what the proofs are about.

**Drafts.** One change to the model often takes several edits. A draft is a
last migration that follows them: `proton migrate --draft` (what **Generate
migration** in Studio does, and the `migrate` MCP tool with `draft`) writes
it, and from then on Studio, `proton run` and `proton migrate` write it anew
at each change of the model. **Finish** (`--finish`) makes it a migration like
the others, and the next change starts another; **Discard** (`--discard`)
deletes the file, and its changes wait for a migration again. `schema.json`
names the open draft. Finish it before you deploy: a database refuses a
migration that changed after it ran.

The development database follows a draft with the difference between the
version it has and the new one, so its rows stay. Where that would lose data,
such as a field that is gone, it asks for a reset instead. What each version
gives is kept in `.proton/drafts/` for this. SQL you add to a draft stays when
it stands between `-- proton: keep` and `-- proton: end`; after any other edit
the draft no longer follows the model, and waits to be finished.

**Indexes.** A declared index is named after its table and columns
(`task_workspace_id_status_ix`), so the order in `@indexes` does not matter.
One that only changes its name is renamed on Postgres, and built again on
SQLite, which cannot rename one. `CREATE INDEX` blocks writes to its table
while it builds. For a large Postgres table, `proton migrate
--concurrent-indexes` puts the indexes on existing tables in a migration of
their own, built with `CREATE INDEX CONCURRENTLY`. That file starts with
`-- proton: no transaction`: Atom runs it one statement at a time, and again
from its start if it was interrupted. In such a file every statement ends
with a `;` at the end of a line and must bear repeating. Partial, GIN or
expression indexes are yours to write in the migration files; they do not
count as drift.

**Squash.** Once the model has settled, `proton migrate --squash` (or
**Squash** in Studio's Data tab, or the `migrate` MCP tool) replaces the
files with one `0001_init.sql` that creates the tables as they stand. SQL
you wrote by hand that must outlive a squash (triggers, partial or
expression indexes, functions) goes between two marker lines:

```sql
-- proton: keep
CREATE INDEX note_title_lower ON note (lower(title));
-- proton: end
```

in a generated file or a file of your own. A squash carries every kept
block, in file order, to the end of the new file. An edit outside a block
would be lost, so squashing refuses unless `--force`; an agent asked in
Studio can carry such edits over. A backfill or other
one-off change needs no marker: it has done its work once the data is
there. A database that applied the old files needs to start fresh.

**Drift.** Edited migrations must still give the tables Cedar describes.
`proton check --migrations` (and `proton test --sql` / `--pg` for their
dialect, the `check` MCP tool with `migrations`, and the Drift section of
Studio's Data tab) runs the generated tables and the migration files in a
scratch database each (SQLite in memory, Postgres in the local Docker
container), reads both back from the database's catalog and compares them.
What decides the data that can exist must match: every field's column, its
type (widening is fine), whether it may be NULL, its default, the foreign
keys (including the tenant ones tenant isolation relies on), unique and
check constraints. Optimizations are free: indexes, extra tables, extra
columns that may be NULL or have a default. A constraint Cedar does not have
is stricter than the rules and is a warning. Each difference names the
migration that brought it in, so an agent's edits keep the guarantees the
proofs give. `proton check --database <url>` compares a running database the
same way, without changing it.

## Development database

**Reset and reseed** in Studio, or `proton db reset [dir]`, wipes the
project's development database, applies every migration, loads every seed
file and says what it holds. Use it after editing a migration
that was already applied, or to get the seed rows back.

Seeds are written as fixtures, the way a tests file has them, and fill any
database: `seeds/0001_demo.toml` holds `[fixtures]` and `[[grant]]`, with
small ids. On Atom an id `n` becomes the UUID
`00000000-0000-4000-8000-<n in hex>`. A file may point at the records of an
earlier one. `proton seeds [dir]` checks each file against the schema and
refuses a reference to a record no seed holds and a record that leaves out a
required field; `proton check` does so too, and nothing is loaded while one
is wrong. The SQL is made when a database is filled; `proton seeds --sql
postgres` prints it. Seeds that fixtures cannot say may be SQL, in
`seeds/postgres/` or `seeds/sqlite/`, and load into that database alone, in
the order of their names. `seeds = true` at the top of `access.tests.toml`
makes the fixtures' records fixtures of the tests too, so cases check the
demo data against the rules. It also says what the seeds leave untried: a role
nobody has, or an action no seeded person is both allowed and refused.

For many records, a seed file generates them, after its fixtures and in the
order written:

```toml
[[generate]]
model = "Human"
count = 500

[[generate]]
model = "Membership"
each = "principal"                 # for each record this field may point at
count = { from = 1, to = 2 }
fields = { roles = ["customer", "customer", "support"] }

[[generate]]
model = "Order"
count = 5000
[generate.fields]
customer = { role = "customer" }
status = ["open", "paid", "paid"]
total = { from = 500, to = 90000 }
note = { of = "{sentence}", share = 0.2 }

[[generate]]
grant = ["viewer", "editor"]
resource = "Order"
principal = "Human"
each = "resource"                  # or "principal"
count = { from = 0, to = 2 }
```

What `fields` leaves out follows from the schema. A reference is to a record
of the same tenant, and of the same parent where both have one; a caller is a
member of the tenant. A required value fits its type and `@length`; an optional
field stays empty, and one with a default keeps it. In `fields`, a list gives
each record one of its items; `{ from, to }` is a range of numbers or of days
(`2026-01-31`), or how many a set holds; `{ role }` a caller with that role;
`{}` anything that fits; and `share` how many of the records have it. Text may
hold `{n}` (the number of the record), `{i}` (its number within `each`),
`{first}`, `{last}`, `{adjective}`, `{noun}`, `{sentence}`, `{paragraph}` and
`{hex}`, with a capital for a capital. With `each`, a record with no room for
another is passed over, and `only_new = true` keeps to the records of the same
file. The same file makes the same records each time, up to
a million in a project; `proton seeds` says how many. `seeds = true` leaves
them out of the tests.

Seeds go into the tables directly, past the API: `created_at` may lie in the
past, and thousands of rows take seconds. So when `proton run` or Studio has
filled a new database, one person of each role signs in and lists every model
through Atom's API. The Run tab and the terminal say what each sees, what
failed, and which models none of them sees any record of.

A project has one development database, which the app runs on, Studio shows
and a reset starts over. `proton.toml` names its kind:

```toml
runtime = "atom"
database = "postgres"   # as without it; or "sqlite"
```

Postgres is a server Studio runs in Docker, with a database per project, named
after its folder and a checksum of where that is. SQLite is a file in the
project, `.proton/atom.sqlite`, and needs no Docker.

```sh
proton db reset
```

The new database is built beside the old one and takes its place only when
every file worked, so a mistake in one leaves the old database as it was. An
open `-- review:` marker in a migration stops the reset, and so does an app
that runs on the database, unless its own **Reset and reseed** asks. Only the
project's own database can be reset, never a server of your own. The database
records its migrations as Atom does, in `app_migrations`, and its seeds in
`proton_seeds`. Row-level security and access tables applied by hand need
applying again.

## Run the app

**Run the app** in Studio's header, or `proton run [dir]`, starts Atom on a
project with `runtime = "atom"`, and Atom's console beside it. It runs on the
project's [development database](#development-database), made from the
migrations and seeds when there is none yet.

```sh
proton run                # Ctrl-C stops everything it started
proton run --fresh        # with the database built anew
proton run --built        # the UI as it is built for production, not live
```

When the schema, the policies, `proton.toml` or a migration changes,
Atom starts again on it. A change that would not work, such as a policy that
does not compile or a model change with no migration yet, leaves the last
version running and says why. An open [draft](#migrations) follows
the model by itself. A changed seed file, or an edited migration that was
already applied, needs **Reset and reseed** (`--fresh`).

When `ui/ui.toml` says how to start [the app's own UI](#build-the-ui), the run
installs and serves it too, with Atom under `/atom/`, and follows its changes.
The agent that builds the UI fills that in. **Open the app** then opens it in
your browser, signed in as the first of the app's users.

Studio lists the people in the database. **App** opens the app's own UI signed
in as one of them, **Console** Atom's console with the form filled in. Everyone has the same
password, `atom-development`, which is written to the development database only. The
console fills the form in from the link, on this machine only.

The run is the project's Docker Compose project: PostgreSQL, unless the app is
on SQLite, Atom, the UI's development server on Node.js, which follows the
files of `ui/`, and [the project's own services](#other-services). **Build** in the Run tab, or `--built`, builds the UI with the
files of a deployment and shows that instead of the live one. One run at a time
holds a project.

Atom is the image of Proton's version, `ghcr.io/absmach/atom:2.0.0-rc.3`, or
the one `ATOM_IMAGE` names, which is pulled the first time. To run an Atom you
changed, build its image with `make dev` at the repository's root and name it:
`ATOM_IMAGE=ghcr.io/absmach/atom:latest`. It sees the project where it is, writes as its owner, has its
own console and is taken away with the run. An Atom older than Proton apps is
refused, and the run says to pull a newer one.

### Other services

What else the app needs, such as Redis, a broker or a server of your own, is in
`compose.yaml` beside `proton.toml`, a Docker Compose file. Its services start
once Atom runs, in the same Compose project and network, and stop with it. What
it says under `atom` or `web` is added to those two containers, and a service
that `atom` depends on starts before it. The file is
read by `docker compose config`, so includes, `.env` and profiles work as they
do there.

A container can be given any part of the machine, and an agent may edit the
file. So nothing of it runs before a person agreed to exactly what Compose read
from it: **Run them** in the Run tab, or `proton run --accept-services`. The
checksum of that is kept in `~/.config/proton/run-services/`, outside the
project. Until they agree to a change, what runs stays as it was.

`proton deploy` takes the same services into `deploy/compose.yml` with
`extends`, so `compose.yaml` stays the one place that says what they are.

## Deploy the app

`proton deploy [dir]` writes what runs the app in production with Docker
Compose to `deploy/`: PostgreSQL, Atom on the project's folder, which applies
its migrations as it starts, and the app's UI, built in a container with the
`install` and `build` commands of `ui/ui.toml` and served by Caddy, which
forwards `/atom/` to Atom without the prefix, as `proton run` does.

```sh
proton deploy                      # deploy/compose.yml, Caddyfile, web.Dockerfile, .env
proton deploy --ui-out build       # the UI's build is in ui/build, not ui/dist
cd deploy && docker compose up -d --build
```

It writes nothing while the PostgreSQL migrations are missing, behind the
model or an open draft, nor while someone may do more than a person last
accepted on this machine (`--accept-wider` accepts it). `.env` holds the deployment's secrets, made the first
time and kept after, and `.gitignore` keeps it out of git. The UI is on port
8000 (`WEB_PORT`); Atom's console and API are on `127.0.0.1:8080`
(`CONSOLE_PORT`) only. An app without a UI of its own, or that skips it, is
Atom and its database, on port 8080 (`ATOM_PORT`). Behind HTTPS, name the
domain in the Caddyfile and set `ATOM_AUTH_COOKIE_SECURE=true`.

Atom is the image of Proton's version, `ghcr.io/absmach/atom:2.0.0-rc.3`,
or `ATOM_IMAGE`. `make release` at the repository's root builds that image
from its release tag and publishes it;
`ghcr.io/absmach/atom:latest` is the main branch's Atom, older than Proton
apps. In production Atom starts only when the app declares what Atom needs of it,
such as who may make a tenant or manage its members, and leaves out the
optional parts (files, certificate authorities, endpoints, the check API)
only by name; `proton run` lets them be left out. `proton check` and Studio's
Problems list what the app leaves out, and `proton deploy` writes nothing
while Atom would refuse it: declare them, as a new app does in
`schema/core.cedar`, or leave out what is optional on purpose with
`proton deploy --without files,pki`, which writes `ATOM_APP_WITHOUT`.
`proton check` also warns, and Atom starts all the same, when no rule permits
`delete` on a kind of caller, so nobody can delete one, and when a rule for
`create` is on a caller or the tenant model, where Atom asks for something
else. The UI's build is served as
files, so a UI with a server of its own (Next.js, SvelteKit with a server,
htmx) is not deployed this way yet.

## Lists, indexes and the database

A row filter decides one record. An API also lists, filters, sorts and
joins, and each of those can leak what the rules hide or be slow without
the right indexes. Proton covers them from the same rules.

**List queries** (`proton list`, the `list` tool, the Data tab). The
records of a model a caller may read, as the read rule decides for one
record. A field with a read rule of its own (`read.budget`) comes back NULL
where the caller may not read it, and filters and sorts on it only see the
readable values, so neither can be used to learn a hidden one; unreadable
values sort last. `search` finds words, each in any `@search`
field the caller may read: any part of a word, in any case. On PostgreSQL the
migration gives each such field a trigram index (the `pg_trgm` extension),
which serves words of three characters or more; SQLite reads every record the
caller may. Joined records come along only where their own read rule
allows. Pages follow a keyset cursor (the last row's sort value and id).
`proton test --sql` lists every model for each caller and tenant of the
test cases and checks the records, and the hidden fields, against the
evaluator.

**No hidden reads.** A field the caller may not read must not decide
whether they can read the record, or listing the records reveals it. The
`no_hidden_read` property proves it for every field with a read rule.

**Index advice** (`proton advise`, the `advise` tool, the Data tab). The
indexes the row filters and lists lean on, read off the rules: a compared
field after the tenant column, both columns of a join table a rule checks
membership in (the caller's first when lists use it), and each reference column a list comes back through when a
rule follows references to the caller (`resource.post.author == principal`). The rules of other actions are asked about one record, found
by its id, so only their membership checks count. Advice says when an index
on the field alone is there, which may be enough; filters and sorts of your
own are not in the rules, so declare indexes for them yourself. Studio's **Add to model** writes it as `@indexes`, and the
next migration creates it. Advice also names the callers whose names have no
search index: a `search` looks through a caller's name without being told, and
PostgreSQL then reads every record, even where other `@search` fields have an
index. `@search name: String` in the entity adds one. On a connected database, **Explain lists** runs
every list query through the planner and flags whole-table scans.

**Row-level security on Atom** (`proton rls --to <login>`, Postgres). Lets one
other database login, such as a reporting tool's, read what the caller it names
in `atom.caller` and `atom.tenant` may read; membership, roles, platform roles
and whether the caller is active come from Atom's tables. Everything is in the
schema `atom_rls`, made anew each time; a model with field read rules is read
there, with the hidden fields NULL. It is for reading only. The script refuses a
login that has rights to those tables from elsewhere, and a database has one such
login.

**Row-level security on Proton alone** (`proton rls`, Postgres). The same rules enforced by
the database on every query, including joins and reports Proton did not
write: a `SECURITY DEFINER` check function per model and action, a policy
per table and action, field update rules as a trigger and field read rules
as a `<table>_visible` view. The application only sets `proton.caller`,
`proton.caller_kind`, `proton.tenant` (and optionally `proton.now`);
membership and roles, with inheritance, are read from the membership table,
so a client cannot claim a role. Apply it as the tables' owner and connect
the application as another role. `proton test --pg` runs the test cases
and a sweep of every caller over every record through it, against the
evaluator.

**Materialized access** (`@materialize`). For a model whose read rule takes
deep paths, who may read each record is kept in `<table>_access`, filled by
the read filter for every principal and refreshed by triggers on every table
the rule reads; its list query becomes one indexed lookup. The refresh is a
full one, so the cost grows with records times principals: use it where the
paths, or **Explain lists**, show the need. Rules that read `context.now`
or the clock cannot be stored and are refused.

## Built-in properties

| Property | Holds when |
|---|---|
| `writes_imply_reads` | whoever can update or delete a record can read it, and its `@revision`, which the write must send |
| `open_to_members` | a member with no role and no grant is refused some record, for update, delete and each action of the app's own |
| `no_self_grant` | writing a field that holds people (owner, members, assignee) cannot give the writer access they would lose with their roles, to the record or to what other models decide through it (a project's members and its tasks), nor may a record that links people to one; nobody puts themselves in a group of callers that grants can go to; and moving a record (its group, its project) gives nothing that comes with the new place, unless a role that `update.<field>` asks for says so |
| `no_dead_rules` | every allow rule can grant something, and every deny rule takes something away |
| `no_hidden_read` | a field the caller may not read never decides whether they can read its record, so listing reveals nothing about it |
| `sql_is_the_rule` | the generated SQL, for PostgreSQL and SQLite, is true exactly where the rule allows: a check of Proton, not of the app |

A model can switch one off with a reason:

```cedar
@skip_no_self_grant("admins may take over projects; audited elsewhere")
entity Project in [Workspace] { ... };
```

## Examples

- `examples/projects`: the schema above, with fourteen findings.
- `examples/projects-fixed`: the same after the fixes; everything proves.
  `proton diff examples/projects examples/projects-fixed` lists what changed.
- `examples/fleet`: devices as callers, extending the built-in `Device`.

## Layout

| Path | Contents |
|---|---|
| `crates/proton-core` | Cedar front end, schema resolver, Cedar validation and translation, Policy IR, evaluator, SQL, list queries, index advice, row-level security and materialized access, SMT generation, verification |
| `crates/proton-z3` | Z3 as the solver (the system libz3, or compiled in with `bundled`) |
| `crates/proton-engine` | what Proton does with a project: the checks, the MCP server, the SQLite and Postgres sandboxes, the database, migrations and seeds, the app's run and its gateways, the canvas; and in `studio`, what Studio does on top: the project and its changes on disk, starting the agents and what they are asked. It knows of no UI toolkit |
| `crates/proton-cli` | the `proton` binary: its commands, over `proton-engine` |
| `crates/proton-server` | `proton serve`: the same over HTTP, for a Studio in a browser or a web view on this machine |
| `crates/proton-harness` | agent turns: running Claude Code, Codex, Pi or OpenCode, snapshots, checks, undo |
| `apps/studio` | Studio's pages (React, Vite), built on the shared `packages/` |
| `apps/desktop` | Atom Studio, the desktop app (Tauri): a window on `proton-server`, in process |
| `plugin` | the coding agents' plugin: its skills and the MCP server |

`cargo test` runs the tests of the default crates, `make test-proton` those of
the app too.

## Licence

Apache-2.0 (to be confirmed).
