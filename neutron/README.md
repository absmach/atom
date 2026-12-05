# Neutron

Neutron reads an application's data model and access rules, written in TOML
with [Cedar](https://www.cedarpolicy.com/) conditions, and **proves** what
those rules allow. It is meant for
schemas that agents write: the rules compile, the tests pass, and Neutron
still finds the request that gets through, as concrete records you can read.

Every check ends in one of three results:

- **proved**: holds for every possible record, caller and role, not only for
  test fixtures;
- **refuted**: comes with a counterexample, which is replayed through Cedar's
  authorizer and through Neutron's own evaluator before it is shown;
- **unknown**: the solver gave up; this never counts as passing.

Neutron generates a Cedar schema from the models and Cedar policies from the
rules, and validates them with Cedar; Cedar decides requests at runtime. From
the same rules it generates SQL tables and row filters (Postgres and SQLite),
and checks Cedar, the evaluator and the SQL against each other on the test
fixtures.

Neutron is meant to become the kernel crate of Atom: it turns models and
rules into a checked app model (data model, access layer, proofs), and Atom
binds that model to storage, GraphQL and agent-written WASM functions. The
diagram and the boundary are in
[docs/design.md, "Neutron inside Atom"](docs/design.md#neutron-inside-atom).

Status: prototype. The design is in [docs/design.md](docs/design.md).

## Quick start

```sh
make build   # neutron binary (release) and the Studio UI; first build compiles Z3
make run     # build, then open Neutron Studio on examples/projects at :4321
make clean   # remove build outputs, caches and temporary files
```

`make run PROJECT=examples/fleet PORT=8080` picks another project or port.

## A project

```text
schema/*.toml        models, roles and access rules
access.props.toml    properties to prove (optional)
access.tests.toml    fixtures and expected decisions (optional)
```

```toml
tenant = "Workspace"
roles = ["admin", "editor", "viewer"]

[role_includes]
admin  = ["editor"]
editor = ["viewer"]

[model.Project.fields]
workspace = "Workspace"
owner     = "User"
members   = { type = "User[]", through = "ProjectMember" }
status    = { enum = ["draft", "active", "archived"], default = "draft" }

[model.Project.access]
read   = 'principal in resource.workspace.viewer || resource.members.contains(principal) || resource.owner == principal'
update = 'principal in resource.workspace.editor || resource.owner == principal'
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

Roles are Cedar entities: `principal in resource.workspace.editor` holds when
the caller is an editor (or an admin) of the project's workspace. Optional
fields need `resource has f && ...`, which Cedar's validator enforces. A
`cedar = '''...'''` key holds full Cedar policies for a model.

## Commands

| Command | What it does |
|---|---|
| `neutron check [dir]` | compile the schema, report problems with codes and hints |
| `neutron prove [dir]` | built-in and declared properties; `-v` shows decision traces, `--smt` the solver queries |
| `neutron matrix [dir]` | who can do what, per role, decided by the solver |
| `neutron diff old new` | which requests gain or lose access between two versions |
| `neutron test [dir] --sql` | run test cases through Cedar, the evaluator and the generated SQL on SQLite |
| `neutron explain [dir] --caller user:12 --tenant 1 --model Project --id 100 --action read` | the deciding Cedar policy and the evaluator's trace |
| `neutron cedar [dir] [--out dir]` | the generated Cedar schema and policies |
| `neutron sql [dir] --dialect sqlite --as editor` | tables and row filters |
| `neutron studio [dir]` | the Studio UI: diagram, proofs, matrix, SQL sandbox, tests, Cedar, editor |
| `neutron ir [dir]` | the compiled Schema IR as JSON |

Most commands take `--json`.

## Built-in properties

| Property | Holds when |
|---|---|
| `tenant_isolation` | no action reaches a record outside the caller's tenant, or reaches it as a non-member |
| `writes_imply_reads` | whoever can update or delete a record can read it |
| `no_self_grant` | writing a field that holds people (owner, members, assignee) cannot give the writer access they would lose with their roles |
| `no_dead_rules` | every allow rule can grant something, and every deny rule takes something away |

A model can switch one off with a reason:

```toml
[model.Project.verify.skip]
no_self_grant = "admins may take over projects; audited elsewhere"
```

## Examples

- `examples/projects`: the schema above, with seven findings.
- `examples/projects-fixed`: the same after the fixes; everything proves.
  `neutron diff examples/projects examples/projects-fixed` lists what changed.
- `examples/fleet`: devices as callers, extending the built-in `Device`.

## Layout

| Path | Contents |
|---|---|
| `crates/neutron-core` | schema compiler, Cedar generation and translation, Policy IR, evaluator, SQL and SMT generation, verification |
| `crates/neutron-z3` | Z3 as the solver, compiled into the binary |
| `crates/neutron-cli` | the `neutron` binary, the SQLite sandbox and the Studio server |
| `apps/studio` | Studio UI (Svelte 5, Svelte Flow, elkjs) |

`cargo test --workspace` runs the tests; `cd apps/studio && pnpm dev` serves
the UI with hot reload against a running `neutron studio`.

## Licence

Apache-2.0 (to be confirmed).
