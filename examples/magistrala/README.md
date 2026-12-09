# Magistrala on Atom, as a Neutron app

Magistrala's model — workspaces, users, devices, groups, channels and their
connections — and Magistrala EE's rules engine and alarms, written as Cedar
models and rules. Atom runs it: `ATOM_APP_DIR=examples/magistrala`.

| File | What it is |
|---|---|
| `schema/magistrala.cedarschema`, `magistrala.cedar` | the core: workspaces (Atom tenants), groups (nested), devices in groups, channels with publishers and subscribers, `publish` and `subscribe` |
| `schema/magistrala-ee.cedarschema`, `magistrala-ee.cedar` | the EE rules engine and alarms: rules on input channels, alarms a rule raises, assigning, acknowledging and resolving them |
| `migrations/*/0001_magistrala.sql` | the core's tables, as `neutron migrate` wrote them |
| `migrations/*/0002_rules_and_alarms.sql` | what adding the EE models changed: two tables, and grant checks that now allow the new templates |
| `access.tests.toml` | 25 cases, run through Cedar, Neutron's evaluator, and the SQL on SQLite and Postgres (`neutron test --pg`) |
| `scenario.py`, `run-scenario.sh` | the whole thing over HTTP on a real Postgres: 56 steps |

What changes against Magistrala today:

- **No projection.** Rules and alarms are rows of the app's own tables in
  Atom's database, read and written through Neutron's plans. Magistrala EE
  writes a rule to its own database and projects it into Atom's resource
  store, rolling the rule back when the projection fails.
- **No id lists.** Listing alarms is one query. Magistrala EE first asks Atom
  for every id of the rules a caller may read, 100 per round trip, then
  filters alarms by that list in its own database: the cost grows with the
  number of rules a caller may read, before the first alarm is read.
- **Grants and custom roles at runtime**, in Cedar templates the prover checks:
  `channel_viewer` on a group covers every channel in it and its subgroups;
  `alarm_reader` on a rule covers its alarms.
- **The broker's question** — may this device publish on this channel — is
  `POST /app/check` with `action: "publish"`, the same rule the tests prove.
- **Connections and members** — who may publish on a channel, who may read it
  — are `GET /app/holders`: the workspace's members whose rules allow the
  action, from the same rules, with no second relation store to keep in step.
- **Personal access tokens** are Atom's scoped tokens: a ceiling naming
  `app:Channel` and `read` in one workspace reads that workspace's channels
  and nothing else. Magistrala's PATs can also name single entities; a limit
  on one record allows nothing here yet.

Run the scenario: `PG=postgres://user:pass@host:5432 examples/magistrala/run-scenario.sh`.
