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

## Quick start

```sh
make build     # the neutron CLI, the Studio UI and the desktop app; first build compiles Z3
make run       # build, then open Neutron Studio (desktop) on examples/projects
make install   # build, then install neutron and neutron-studio into ~/.local/bin
make clean     # remove build outputs, caches and temporary files
```

`make run PROJECT=examples/fleet` opens another project.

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
| `neutron test [dir] --sql` | run test cases through Cedar, the evaluator and the generated SQL on SQLite; `--pg` on Postgres (a local Docker container, or `--pg-url`) |
| `neutron explain [dir] --caller user:12 --tenant 1 --model Project --id 100 --action read` | the deciding Cedar policy and the evaluator's trace |
| `neutron cedar [dir] [--out dir]` | the effective Cedar schema (with generated actions and roles) and the policy set |
| `neutron sql [dir] --dialect sqlite --as editor` | tables and row filters |
| `neutron ir [dir]` | the compiled Schema IR as JSON |
| `neutron mcp [dir]` | the tools below for coding agents, over MCP (stdio) |

Most commands take `--json`.

## Agents (MCP)

`neutron mcp [dir]` serves the project to a coding agent over the Model
Context Protocol: `check`, `prove`, `diff`, `matrix`, `explain`, `test` and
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

Neutron Studio is a desktop app (Tauri): `neutron-studio [dir]`, or
`make run PROJECT=examples/fleet`; **Open…** switches to another project
folder, and a folder without a Cedar schema shows a welcome screen. It shows the data model, proofs, the
matrix, SQL with a SQLite sandbox, tests and explain, the Cedar, and an
editor. The **Agent** pane runs your own Claude Code or Codex (picked from
a list; the red ✕ stops it and closes the pane) in a terminal, in the project folder, with Neutron's MCP tools configured
for that run only (nothing is written to their settings); Claude Code also
gets the plugin, so it has the Cedar skill. Proofs re-run on
every save, the agent's included, and a refuted check has an **Ask the agent
to fix this** button that hands it the finding. `make bundle` builds
installable packages. On Linux it needs WebKitGTK 4.1.

`make install` also puts the plugin in `~/.local/share/neutron/plugin`.
`make install PREFIX=/usr/local` installs elsewhere; `make uninstall` removes
it. `make run` and `make install` build in release mode.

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
| `crates/neutron-z3` | Z3 as the solver, compiled into the binary |
| `crates/neutron-cli` | the `neutron` binary, the MCP server, the SQLite and Postgres sandboxes, the Studio server the app runs |
| `apps/studio` | Studio UI (Svelte 5, Svelte Flow, elkjs, xterm.js for the agent pane) |
| `apps/desktop` | the desktop app: Studio server in process, project picker, agent terminal (Tauri 2, portable-pty) |
| `plugin` | the Claude Code plugin: the neutron-cedar skill and the MCP server |

`cargo test` runs the tests (the desktop crate is left out of the default
build). After changing the UI, `make ui` rebuilds it; a running debug build
of the app (`cargo run -p neutron-desktop -- examples/projects`) serves the
new files on reload.

## Licence

Apache-2.0 (to be confirmed).
