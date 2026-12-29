# Magistrala on Atom, as a Proton app

Magistrala's model (workspaces, people, devices, groups, channels and their
connections), Magistrala EE's rules engine and alarms, and the UI's
dashboards, written as Cedar models and rules. Atom runs it with
`ATOM_APP_DIR=examples/magistrala`: the app's tables live in Atom's
database, and every read, write and check goes through Proton's plans.

This folder also shows the way there from Magistrala as it runs today, on
Atom's generic resource store: run Magistrala's stack and UI on this Atom,
switch Atom to the app, and import the existing data.

| File | What it is |
|---|---|
| `schema/magistrala.cedarschema`, `magistrala.cedar` | the core: workspaces (Atom tenants), groups (nested), devices in groups, channels with publishers and subscribers, `publish` and `subscribe` |
| `schema/magistrala-ee.cedarschema`, `magistrala-ee.cedar` | the EE rules engine and alarms: rules on input channels, alarms a rule raises, assigning, acknowledging and resolving them |
| `schema/magistrala-dashboards.cedarschema`, `magistrala-dashboards.cedar` | dashboards: private to their author, shared with the workspace, or granted to chosen people to view or edit |
| `migrations/postgres/`, `migrations/sqlite/` | the tables, for each database |
| `access.tests.toml` | 61 cases, run through Cedar, Proton's evaluator, and the SQL on SQLite and Postgres |
| `scenario.py`, `run-scenario.sh` | the whole thing over HTTP on a real Postgres: 77 steps |
| `docker-compose.proton.yaml` | over Magistrala's Compose file: its Atom runs this app |
| `import-from-magistrala.sql`, `.sh` | moves a running Magistrala's data into the app's tables, once |

## Results

- **Proofs:** 171 checks, 168 proved, 0 refuted, 3 skipped, each with its
  reason. Operators assign alarms to themselves too: that is how one takes
  an alarm.
- **Test cases:** all 59 agree across Cedar, the evaluator, SQLite and
  Postgres. All 100 lists match the evaluator, and hidden fields stay hidden.
- **Migrations:** on both databases they give the tables Cedar describes
  (`studio check --migrations`).
- **Scenario:** 76 of 76 steps, over HTTP on Postgres. It covers:
  - groups, channels and connections;
  - what the broker asks (may this device publish or subscribe);
  - grants;
  - rules, whose input only operators choose, and alarms raised by the rules
    engine as a service account with the `engine` role;
  - dashboards: private, shared with the workspace, and given to an editor;
  - who holds an action on a record;
  - scoped tokens (Magistrala's PATs);
  - audit;
  - the workspace boundary.
- **Magistrala's own stack and UI on this Atom** (Docker, `ghcr.io/absmach/atom:latest`):
  - Signing in, creating a workspace, a device, a channel, the connection
    (publish and subscribe), a group, a dashboard and a rule, and the alarms
    and members pages all work.
  - Switching that running Atom to this app kept the UI working. This was before
    Atom 2: see step 5.
  - The import moved the group, channel, connections, rule and dashboard
    into the app's tables. Running it again changes nothing.
  - Through `/app`, the admin sees them, and `holders` answers who may
    publish on the channel (the device).

## Run it

Paths: this repository is `$ATOM` (Proton is in it, under `proton/`), and a
Magistrala checkout is `$MG` (`~/go/src/github.com/absmach/magistrala`).

### 1. Build Atom locally

```sh
cd $ATOM
cargo build --release -p atom   # target/release/atom-server, for the scenario
make dev                        # the image ghcr.io/absmach/atom:latest, for the stack
```

### 2. Check the app

```sh
N=$ATOM/proton/target/release/studio   # cd proton && cargo build --release -p studio-cli
$N prove examples/magistrala
$N test examples/magistrala --sql
docker run -d --name atom-magistrala-pg -e POSTGRES_USER=atom -e POSTGRES_PASSWORD=atom \
  -p 127.0.0.1:55432:5432 postgres:18.4-alpine
$N test examples/magistrala --pg --pg-url postgres://atom:atom@127.0.0.1:55432/postgres
$N check examples/magistrala --migrations
```

### 3. The scenario

Atom runs on the host against a fresh database in that Postgres:

```sh
PG=postgres://atom:atom@127.0.0.1:55432 BIN=target/release/atom-server examples/magistrala/run-scenario.sh
```

### 4. Magistrala's stack and UI on this Atom

This is Magistrala as it runs today: its services keep devices in Atom's
callers, and channels, rules and groups in Atom's generic store. Run it as a
Compose project of its own (`mgproton` here), so the containers and volumes
of another Magistrala on the machine stay as they are.

```sh
cd $MG
make check_certs docker/.env.tokens      # once: certificates and service tokens
C="docker compose -f docker/docker-compose.yaml --env-file docker/.env --env-file docker/.env.tokens -p mgproton"
ATOM_IMAGE=ghcr.io/absmach/atom:latest $C up -d
```

Atom starts without the broker (nginx's AMQP proxy, which needs Atom
itself), so one `up` brings the whole stack up; Atom's events wait in its
outbox until the broker is there. Magistrala's own `make run_latest` starts
the chain up to nginx first, for Atoms that still need the broker at boot.

The UI is on http://localhost:3000. Sign in as `admin` with
`ATOM_ADMIN_SECRET` from `$MG/docker/.env`. Then create a workspace,
devices, channels, connections, groups, rules and dashboards there.

After a change to Atom: `make dev` in `$ATOM`, then
`ATOM_IMAGE=ghcr.io/absmach/atom:latest $C up -d --no-deps --force-recreate atom`.

### 5. Switch Atom to the app, and import

```sh
O="-f $ATOM/examples/magistrala/docker-compose.proton.yaml"
ATOM_IMAGE=ghcr.io/absmach/atom:latest ATOM_MAGISTRALA_APP=$ATOM/examples/magistrala \
  docker compose -f docker/docker-compose.yaml $O --env-file docker/.env --env-file docker/.env.tokens \
  -p mgproton up -d --no-deps atom
$ATOM/examples/magistrala/import-from-magistrala.sh $MG
```

> **Important** This step does not work with Atom 2. Atom refuses a database that
> already ran without an app (`app migration history diverges`), and the tables
> the import reads are gone from it (`migrations/015_retire_old_engine.sql`,
> `016_retire_object_groups.sql`). To try the app on Atom 2, start it on a fresh
> database, as the scenario does.

**Besides `admin` and `member` there are three roles.** `operator` runs devices and
channels, and includes `group_operator`: who has access follows from the groups,
so only its holders make groups and move a device, a channel or a rule from one to
another. `engine` alone raises alarms. The import gives it to nobody: do that once,
for the rules engine's service account.

**The import is one transaction, and running it again changes nothing.** It
brings over:

| From | To |
|---|---|
| Atom's `tenant-admin` role | the workspace's `admin` |
| every member, and every device of a workspace | members of that workspace |
| object groups and their nesting | `group` |
| resources of kind `channel` | `channel`, in its group |
| entity groups | `device.group` |
| direct policies to publish or subscribe | `channel_publishers`, `channel_subscribers` |
| the rules engine's rules | `rule` |
| the alarms service's alarms | `alarm` |
| the UI backend's dashboards | `dashboard` |
| dashboards shared with chosen people | `dashboard_viewer` or `dashboard_editor` grants |

It reads the other services' databases through `dblink`, with their settings
from `$MG/docker/.env`.

### 6. Stop or remove

```sh
$C down       # stop, keep the data
$C down -v    # stop and delete this project's volumes
docker rm -fv atom-magistrala-pg
```

## What changes against Magistrala today

- **No projection.** Rules, alarms and dashboards are rows of the app's own
  tables in Atom's database, read and written through Proton's plans.
  Today Magistrala EE writes a rule to its own database and projects it into
  Atom's resource store, rolling the rule back when the projection fails.
- **No id lists.** Listing alarms is one query. Today Magistrala EE first
  asks Atom for every id of the rules a caller may read, 100 per round trip,
  then filters alarms by that list in its own database. The cost grows with
  the number of rules a caller may read, before the first alarm is read.
- **Grants and custom roles at runtime,** in Cedar templates the prover
  checks:
  - `channel_viewer` on a group covers every channel in it and its subgroups;
  - `alarm_reader` on a rule covers its alarms;
  - `dashboard_editor` on a dashboard lets someone change it, but not whom
    it is shared with.
- **The broker's question,** whether this device may publish on this
  channel, is `POST /app/check` with `action: "publish"`: the same rule the
  tests prove.
- **Connections and members** are `GET /app/holders`: who may publish on a
  channel, and who may read it. The answer is the workspace's members whose
  rules allow the action, worked out from the same rules, with no second
  relation store to keep in step.
- **Personal access tokens** are Atom's scoped tokens. A ceiling naming
  `app:Channel` and `read` in one workspace reads that workspace's channels
  and nothing else. A PAT naming single entities is an `object` limit: it
  reaches those records only.

## Not done yet

- **Magistrala's services still write to the old places.** They use Atom's
  generic resources, object groups and direct policies, and their own
  databases. After the import, what they create goes there, not to the
  app's tables, until each service calls Atom's `/app` API instead. The
  change per service:

  | Today | On the app |
  |---|---|
  | channel and group CRUD | `/app/create`, `/app/update`, `/app/delete` |
  | creating and deleting a device, or changing its status | Atom's own API: `createEntity`, `deleteEntity`, `updateEntity` |
  | a device's fields (its group) | `/app/update` |
  | connect and disconnect | `/app/members` |
  | the broker's auth | `/app/check` with `publish` or `subscribe` |
  | the rules engine | `Rule` |
  | the alarms service | `Alarm`, created by the rules engine's service account, with the `engine` role |
  | the UI backend's dashboards | `Dashboard` |
  | sharing a dashboard | `/app/grants`, for whoever may `manage_access` (its author) |

  The import is meant for the moment a service switches over.
- **Public dashboards.** A public dashboard (no sign-in) has no equivalent:
  every request here has a caller. The import shares those with the
  workspace instead.
- **Channels card on the UI's home page.** It counted one enabled channel as
  both enabled and disabled. I have not checked whether stock Atom does the
  same.
- **Atom's events.** In this stack they have no queue bound behind nginx, so
  Atom logs `NO_ROUTE` and retries. That is the stack's AMQP setup, not the
  app.
