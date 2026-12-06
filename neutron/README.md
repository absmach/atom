# Neutron

Neutron reads an application's data model and access policies, both written
in [Cedar](https://www.cedarpolicy.com/), and **proves** what those policies
allow. It is meant for schemas that agents write: the policies validate, the
tests pass, and Neutron still finds the request that gets through, as
concrete records you can read.

Every check ends in one of three results:

- **proved**: holds for every possible record, caller and role, not only for
  test fixtures;
- **refuted**: comes with a counterexample, which is replayed through Cedar's
  authorizer and through Neutron's own evaluator before it is shown;
- **unknown**: the solver gave up; this never counts as passing.

The models are a Cedar schema with a few annotations for storage; the access
rules are ordinary Cedar policies, validated by Cedar against that schema and
decided by Cedar's authorizer at runtime. From the same sources Neutron
generates SQL tables and row filters (Postgres and SQLite), and it checks
Cedar, its own evaluator and the SQL against each other on the test fixtures.

Neutron is meant to become the kernel crate of Atom: it turns models and
policies into a checked app model (data model, access layer, proofs), and Atom
binds that model to storage, GraphQL and agent-written WASM functions. The
diagram and the boundary are in
[docs/design.md, "Neutron inside Atom"](docs/design.md#neutron-inside-atom).

Status: prototype. The design is in [docs/design.md](docs/design.md).

## Getting started

You need Rust (`rust-toolchain.toml` pins the version; rustup installs it),
a C compiler and [Z3](#z3). Docker is only needed for `neutron test --pg`;
Claude Code or Codex only for the agent pane.

```sh
git clone https://github.com/absmach/neutron.git
cd neutron
make install
neutron-studio examples/projects
```

`make install` builds in release mode and puts `neutron` (the CLI) and
`neutron-studio` (the desktop app) in `~/.local/bin`, and the Claude Code
plugin in `~/.local/share/neutron`; it says so if
`~/.local/bin` is not on your PATH. `neutron prove examples/projects` runs
the same proofs from the command line.

### Z3

Neutron proves its checks with Z3 and links the Z3 library installed on your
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

To use Neutron from Claude Code or Codex, after `make install`:

```sh
# Claude Code: the plugin brings the neutron-cedar skill and the MCP tools
claude plugin marketplace add absmach/neutron   # or the path of your clone
claude plugin install neutron@neutron
```

Inside Claude Code, `/plugin install neutron --marketplace absmach/neutron`
does both. The skill teaches the agent the Cedar format and annotations and
the check, prove, fix loop; ask it, for example, to "add a Comment model to
this Neutron project with access rules, and prove them".

```sh
# Codex: the skill, and the MCP server in ~/.codex/config.toml
mkdir -p ~/.codex/skills && cp -r plugin/skills/neutron-cedar ~/.codex/skills/
codex mcp add neutron -- neutron mcp .
```

More in [Agents (MCP)](#agents-mcp) and [Claude Code plugin](#claude-code-plugin).

### From the clone

To work from the clone instead of installing:

```sh
make run                              # debug build, then open Studio on examples/projects
make run PROJECT=examples/fleet       # another project
make test                             # run the tests
make build                            # optimized build only
make uninstall                        # remove what make install added
make clean                            # remove build outputs, caches and temporary files
```

`make install PREFIX=/usr/local` installs somewhere else, and
`make install FEATURES=bundled` compiles Z3 in (see [Z3](#z3)).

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

`neutron prove` on this finds that an editor can set `owner` to themselves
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

What Neutron adds to Cedar:

- **Storage annotations.** On attributes: `@type("money")` (or `timestamp`,
  `date`, `duration`, `bigint` on `Long`; `uuid`, `json` on `String`),
  `@length("1,120")`, `@default("draft")`, `@unique`, `@column("...")`,
  `@through("JoinModel")`. On entities: `@table("...")`,
  `@indexes("status; workspace, status")`, `@skip_<property>("reason")`.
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
| `neutron check [dir]` | compile the schema, report problems with codes and hints |
| `neutron prove [dir]` | built-in and declared properties; `-v` shows decision traces, `--smt` the solver queries |
| `neutron matrix [dir]` | who can do what, per role, decided by the solver |
| `neutron diff old new` | which requests gain or lose access between two versions |
| `neutron test [dir] --sql` | run test cases through Cedar, the evaluator and the generated SQL on SQLite; `--pg` on Postgres (a local Docker container, or `--pg-url`). Tables come from the migration files when there are any |
| `neutron explain [dir] --caller user:12 --tenant 1 --model Project --id 100 --action read` | the deciding Cedar policy and the evaluator's trace |
| `neutron cedar [dir] [--out dir]` | the effective Cedar schema (with generated actions and roles) and the policy set |
| `neutron sql [dir] --dialect sqlite --as editor` | tables and row filters |
| `neutron migrate [dir] --dialect postgres --name "add notes"` | write the table changes since the last migration to `migrations/<dialect>/`; `--check` lists pending changes and files changed by hand |
| `neutron ir [dir]` | the compiled Schema IR as JSON |
| `neutron mcp [dir]` | the tools below for coding agents, over MCP (stdio) |

Most commands take `--json`.

## Agents (MCP)

`neutron mcp [dir]` serves the project to a coding agent over the Model
Context Protocol: `check`, `prove`, `diff`, `matrix`, `explain`, `test`, `migrate` and
`cedar`. Each call reads the files again, so the agent sees its own edits.
`prove` returns only what did not prove, each with its counterexample.

```sh
# Claude Code
claude mcp add neutron -- neutron mcp /path/to/project
```

```toml
# Codex: ~/.codex/config.toml
[mcp_servers.neutron]
command = "neutron"
args = ["mcp", "/path/to/project"]
```

### Claude Code plugin

`plugin/` is a Claude Code plugin with the **neutron-cedar** skill (how to
write and annotate the Cedar schema, policies, properties and tests, and how
to fix what the proofs refute) and the MCP server above. This repository is
also its marketplace:

```sh
/plugin install neutron --marketplace absmach/neutron
# or, from a shell
claude plugin marketplace add absmach/neutron && claude plugin install neutron@neutron
```

The plugin runs `neutron` from PATH (`NEUTRON_BIN` overrides it). For
Codex, copy the skill: `cp -r plugin/skills/neutron-cedar ~/.codex/skills/`.

## Desktop app

Neutron Studio is a native desktop app built with
[GPUI](https://www.gpui.rs) and [GPUI Kit](https://gpui-kit.com):
`neutron-studio [dir]`, or `make run PROJECT=examples/fleet`. It reads the
project with Neutron's own crates, in process, and reloads whenever a file in
the folder changes, whoever changed it.

**Source & model** shows the Cedar sources beside the model graph; the
graph's card also edits the model (add, drop or make optional an attribute,
add or remove a model), rewriting just that declaration in the schema file.
**Cedar** shows the effective Cedar schema and policies Neutron generated,
**SQL** the migrations (editable), the row filters and a SQLite sandbox.
**Proofs** proves the properties on every change and shows each
counterexample; **Matrix** shows what each role may do; **Tests** runs
`access.tests.toml` through Cedar, the evaluator and SQLite; **Inspect**
picks a caller from the fixtures, shows every record and action it may
touch, and explains any one decision (which rules held, what Cedar
matched, what each field allows), saving it as a test case if you like.

The **Agent** pane runs your own Claude Code or Codex in a terminal in the
project folder, with Neutron's tools for that run only; while it runs, the
source editor is read-only. Panels resize, fold and swap from the dividers
between them. Opening another folder is being moved over from the earlier
web UI (kept on the `tauri` branch). `neutron-studio mcp [dir]` is Neutron's MCP server, so an agent
started from the app needs nothing else installed.

`make install` and `make run` are described in
[Getting started](#getting-started).

## Migrations

The tables are yours to adjust; the row filters are not. `neutron migrate`
(or **Generate migration** in Studio's SQL view) writes the table changes
since the last migration as a numbered file in `migrations/postgres/` or
`migrations/sqlite/`, beside `schema.json`, a snapshot of what it generated.
New tables, columns and indexes are written as SQL; anything that can lose
data or needs a table rebuilt is written as a `-- review:` comment with the
statement commented out. Edit the files by hand or let an agent do it: Neutron
marks files changed since it wrote them, the next migration still contains
only what the schema changed, and `neutron test --sql` / `--pg` build their
tables from these files, so your edits run against the test cases. Row
filters are generated from the policies on every query and never written to
a migration: they are what the proofs are about.

## Built-in properties

| Property | Holds when |
|---|---|
| `tenant_isolation` | no action reaches a record outside the caller's tenant, or reaches it as a non-member |
| `writes_imply_reads` | whoever can update or delete a record can read it |
| `no_self_grant` | writing a field that holds people (owner, members, assignee) cannot give the writer access they would lose with their roles |
| `no_dead_rules` | every allow rule can grant something, and every deny rule takes something away |

A model can switch one off with a reason:

```cedar
@skip_no_self_grant("admins may take over projects; audited elsewhere")
entity Project in [Workspace] { ... };
```

## Examples

- `examples/projects`: the schema above, with seven findings.
- `examples/projects-fixed`: the same after the fixes; everything proves.
  `neutron diff examples/projects examples/projects-fixed` lists what changed.
- `examples/fleet`: devices as callers, extending the built-in `Device`.

## Layout

| Path | Contents |
|---|---|
| `crates/neutron-core` | Cedar front end, schema resolver, Cedar validation and translation, Policy IR, evaluator, SQL and SMT generation, verification |
| `crates/neutron-z3` | Z3 as the solver (the system libz3, or compiled in with `bundled`) |
| `crates/neutron-cli` | the `neutron` binary, the MCP server, the SQLite and Postgres sandboxes, the Studio server the app runs |
| `apps/gpui` | Neutron Studio, the native desktop app (GPUI, GPUI Kit) |
| `plugin` | the Claude Code plugin: the neutron-cedar skill and the MCP server |

`cargo test` runs the tests of the default crates, `make test` those of the
app too. `apps/studio` and `apps/desktop` hold the earlier web UI and Tauri
shell while their views move to the native app; they are no longer built.

## Licence

Apache-2.0 (to be confirmed).
