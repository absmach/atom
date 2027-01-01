# Writing Proton projects in Cedar

Proton reads a Cedar schema and Cedar policies, generates SQL tables and row
filters from them, and **proves** what the policies allow. Your job is to
write sources that compile, then make the proofs pass by fixing the policies,
not by weakening the properties.

## Project layout

```text
schema/*.cedarschema  models, the tenant and its roles
schema/*.cedar        access policies
access.props.cedar    properties to prove (optional)
access.tests.toml     fixtures and expected decisions (optional)
proton.toml           the runtime, the app's operations and functions, the jobs that run them later, the
                      hooks that other services call, and what their code takes from the
                      environment, which no rule can read (optional)
operations/*.ts       their code (optional): see the operations guide
```

## The loop

1. Write or change the schema and policies.
2. `check` (MCP tool, or `atom check .`). Fix every problem; each has a
   code, a file and line, and usually a hint. On Atom, read its warnings too:
   a kind of caller nobody can delete, or a `create` rule Atom never asks.
3. `prove` (or `atom prove .`). A refuted check comes with a
   counterexample: the caller, their roles, the records, and for self-grants
   the write. Read it, change the **policy**, prove again.
4. `test` (or `atom test . --sql`) when there is an `access.tests.toml`.
5. Before finishing a change to existing policies, `diff` against the
   previous version (`atom diff old new`) and report any access gained.
   In a Git repository, `release` with the revision that is out does this and
   all of the above, and says what is in the way. What waits there for a person
   is theirs to agree to: show it, and never run `--approve` yourself.

Never mark a check passed that came back `unknown`. Only add a
`@skip_<property>("reason")` when the user agrees the behaviour is intended,
and give the real reason.

## Schema: models

Plain Cedar schema syntax, **no namespaces, no `type` aliases, no `action`
declarations** for read, create, update and delete (Proton generates those; on
Atom an app may declare actions of its own, `action "publish" appliesTo …`). Each `entity` is a model and
becomes a table.

```cedar
@tenant                                   // exactly one: the isolation boundary
entity Workspace {
  name: String,
  @includes("editor") admin: Role,        // Role attributes are the roles
  @includes("viewer") editor: Role,       // @includes: admin also holds editor
  viewer: Role,
};

entity Status enum ["draft", "active", "archived"];   // an enum

@indexes("status; workspace, status")
entity Project in [Workspace] {           // `in [Tenant]`: lives in a tenant
  workspace: Workspace,                   // a required ref to the tenant names its column
  @length("1,120") name: String,
  owner: Human,                           // Human is built in (on Atom)
  @through("ProjectMember") members: Set<Human>,  // join table
  @default("draft") status: Status,
  @type("money") budget?: Long,           // `?`: optional (nullable)
};
```

**Types.** `String`, `Long`, `Bool`, a reference to another entity, an enum
entity, or `Set<Entity>` (a many-to-many join table; `@through("Name")`
names its model, otherwise one is generated). Not supported: records,
`decimal`, `datetime`, `duration`, `ipaddr` extension types, sets of scalars.

**Annotations on attributes**

| Annotation | Meaning |
|---|---|
| `@type("money")` | on `Long`: also `int`, `bigint`, `timestamp`, `date`, `duration`; times are Unix seconds, as `context.now` and a grant's `expires_at` are |
| `@type("uuid")` | on `String`: also `json`, of which a rule can read only `has` |
| `@length("1,120")` | min,max length of a `String` |
| `@search`, `@search("unless sealed")` | a list's `search` looks through this `String`, unless that Bool field of the record is true (text that is encrypted, say); on PostgreSQL it gets an index |
| `@default("draft")` | column default (written as a string) |
| `@unique` | unique column (natural keys: email, serial, sku, slug) |
| `@column("db_name")` | column name, when it differs |
| `@through("ProjectMember")` | join model of a `Set<…>`; never `Membership` |
| `@created`, `@updated` | on a `Long`: the time the record was made, or last written, in Unix seconds; the runtime sets it and refuses one from a client, so a rule may trust it: `context.now < resource.created + 1800` lets an edit in only within 30 minutes |
| `@once` | on an optional field: it can be filled, then neither changed nor emptied (409). For what happens one time, such as `cancelledAt?`: an update rule cannot say it, since it must hold before and after |
| `@revision` | on a `Long`: counts the writes to the record, from 1. Update, delete and set changes must send the one they read as `expected_revision`, else 400; a record that moved on answers 409. Use it on whatever two people may edit, and let them read the field. Not on principals or the tenant |
| `@on_delete("cascade")` | on a reference: the record is deleted with the one it references (a note's tags with the note), and on Atom the grants on it go too; not to a soft-deleted model, and not on a principal, the tenant or a built-in model, which outlive the app's records |
| `@reverse("note")` | on `tags: Set<NoteTag>`: the records whose `note` is this one (no column; `note` gets an index); list filters follow it (`tags.name`); policies cannot read it yet |
| `@includes("editor")` | on a tenant `Role`: this role includes that one |
| `@creator` | on a tenant `Role`: who starts a tenant gets it. Needed only when more than one role is included by no other |
| `@keep_one` | on a tenant `Role`, such as `owner`: the last active member with it cannot leave, be removed or get a lower role (409) |

**Annotations on entities:** `@tenant`, `@table("name")`,
`@indexes("a; b, c")` (`;` between indexes, `,` between field names),
`@unique("note, name")` (no two records in the tenant share these values,
among live ones; `;` between sets, as in `@indexes`),
`@check("startsAt < endsAt && seats > 0")` (every row has it so, whoever
writes it: numbers only, joined by `&&`; it holds while a field is empty),
`@no_overlap("business, startsAt, endsAt unless cancelledAt")` (no two records
with the same business meet in time, however many are written at once; the
second gets 409; needs `@check("startsAt < endsAt")`, and both ends without a
`?`; one that ends as another begins is fine),
`@search("tags.name, owner.name")` (a list's `search` also looks in the
text of related records, through references, sets and `@reverse`, in the
ones the caller may read; one word may match here, another there; on
PostgreSQL the text reached gets an index),
`@materialize` (keep who may read each record in an access table, for read
rules with deep paths; not for rules that read `context.now` or the clock),
`@skip_<property>("reason")`.

**Tenant scope.** A model lives inside a tenant when it has `in [Tenant]`, a
required reference to the tenant, or a required reference to a model that
does. A model of yours outside the tenant must say `@global`: then its rules
alone keep its records from other tenants. Proton adds the tenant column where it is
missing (named after the tenant: `workspace`, `org`), and policies may read
it (`resource.org.viewer`).

**Built-in models** depend on the runtime `proton.toml` names.

- On Atom (`runtime = "atom"`, what new apps use): the callers `Human`,
  `Device`, `ServiceAccount`, `Workload`, `Application` and `Agent`, and
  `Membership` (principal, roles). Atom gives each caller `name` (unique in
  its tenant), `alias`, `external_id`, `status` and an optional tenant.
  There is no `User` or `Product`.
- On Proton's own runtime (no `runtime`): the callers `User` (email, name?,
  status) and `Device` (name, serial, status, product?), with `Product`
  (name, sku) and `Membership`.

Use them by referencing them; declaring `entity Device { location?: String };`
adds attributes. Declaring one of the runtime's own fields again (`@search
name: String` on `Human`) adds your annotations and keeps its constraints.

## Policies

```cedar
permit (principal is Human, action == Action::"read", resource is Project)
when {
  principal in resource.workspace.viewer ||
  resource.members.contains(principal) ||
  resource.owner == principal
};

// Only the owner hands the project over or changes its members.
permit (principal, action in [Action::"update.owner", Action::"update.members"], resource is Project)
when { resource.owner == principal };

forbid (principal, action == Action::"delete", resource is Project)
when { resource.status == Status::"active" }
unless { principal in resource.workspace.admin };

permit (principal is Device, action == Action::"create", resource is Reading)
when { principal == resource.device };
```

- Always `resource is <Model>`; `action == Action::"x"` or
  `action in [Action::"x", Action::"y"]`.
- Actions: `read`, `create`, `update`, `delete` on every model, and field
  actions `read.<field>` / `update.<field>`. A field action is checked after
  the record action, so `read.budget` narrows who sees `budget` among those
  who can read the record. Without a field rule, the record rule decides.
- Roles: `principal in resource.<tenant>.<role>`; on the tenant model itself
  `principal in resource.<role>`.
- `resource.members.contains(principal)` needs the caller's kind in the
  scope (`principal is Human`): a set of `Human` cannot hold another kind of
  caller, and Cedar refuses to ask. `resource.owner == principal` needs none.
- An update rule has to hold before the change and after it, also when a set
  changes. So whoever may change a set only because they are in it cannot take
  themselves out: where people leave, make the link a model of its own
  (`@through`), with a `delete` rule such as `resource.user == principal`.
- Optional attributes need a guard: `resource has handler && resource.handler == principal`.
- Enum values: `Status::"archived"`, never a bare string.
- Readable: record attributes (and their references, `resource.project.owner`)
  and `context.now` (seconds). Not readable yet: attributes of the caller.
- The clock, in the tenant's `time_zone` (an IANA name such as
  `Europe/Belgrade` on the tenant record; UTC without one):
  `context.weekday` (1 Monday to 7 Sunday), `context.hour` (0–23),
  `context.minute` (0–59). Working hours:
  `context.weekday <= 5 && context.hour >= 9 && context.hour < 17`.
  Tests give a tenant fixture a `time_zone` to check them at the suite's `now`.
- `context.operation == "Item.reserve"`: only while that operation of the app runs
  (the `operations` guide). Never in place of who the caller is.
- `manage_members` on the tenant is asked for all that happens to its members. For rules that tell it
  apart, declare `context: { change: String, role: String }` on the action. `context.change` is
  `list_members`, `list_invitations`, `invite` (also to revoke one), `add` (without asking them; also
  whole records of members), `set_roles`, `remove` (another member) or `leave` (the caller's own
  membership). `context.role` is each role that the member or invitation has or would get, asked one by
  one, all to be allowed; "" with none. Admins who manage only plain members:
  `principal in resource.admin && context.change == "invite" && context.role == "member"`, and so on
  with `set_roles` and `remove`. Compare them with `==` or `like`.
- `forbid` always wins over `permit`. With no matching `permit`, the answer is deny.

## What the proofs check

Built in, for every model: `writes_imply_reads` (who can
update or delete can read, the `@revision` too), `open_to_members` (update, delete and your own
actions are not left to every member of the tenant), `no_self_grant` (writing `owner`, `members`, an
assignee cannot give the writer access their roles would not),
`no_dead_rules`, and `no_hidden_read` (a field with a `read.<field>` rule
never decides whether its record can be read). `sql_is_the_rule` checks
Proton itself: refuted, it is a bug to report, not one to work around in the
rules. The usual fixes:

- **no_self_grant refuted** on `owner` or `members`: whoever may write the
  field can set it to themselves and keep access after losing their role,
  so a role-based field rule (even admin-only) does not fix it. Let only the
  current holder write it: `update.owner` / `update.members` when
  `resource.owner == principal`. The same goes for what another model decides
  through it (`read on its Task`: tasks that the project's members read). A
  rule on a set does not see who is added: to let admins add others only,
  declare the link (`@through("ProjectMember")`), permit its `create` when
  `resource.user != principal`, and forbid `update.members`. If role holders
  must reassign it, that is
  a deliberate exception: ask, then `@skip_no_self_grant("reason")`.
- **no_self_grant refuted** on a link or a group (`making a TeamMember cannot
  put the writer in a Team`): what is granted to a group reaches whoever is in
  it. Ask for `resource.user != principal` in the link's `create`, or
  `resource != principal` in `update.teams`, and forbid changing who a link
  names. No proof asks who may put one group in another: check that by hand.
- **no_self_grant refuted** on a reference (`moving a Channel by group`): access
  comes with the place, so whoever may set the field takes the record to where
  they have more. Give the field a rule that asks for a role:
  `update.group` when `principal in resource.workspace.group_operator`.
- **open_to_members refuted**: the rule has no condition that any member
  fails. Ask for a role, an owner or a grant. A board that everyone edits on
  purpose says so: ask, then `@skip_open_to_members("reason")`.
- **writes_imply_reads refuted**: the update or delete condition must imply
  the read condition; widen read or narrow write. On a `@revision` field, widen
  its `read.<field>`: a write must send it.
- **no_hidden_read refuted**: the record's read rule looks at a field the
  caller may not read, so listing the records reveals it. Take the field out
  of the read rule, or widen the field's read rule to everyone who may read
  the record.
- **no_dead_rules**: a policy can never fire (a role that cannot hold, a
  forbid covered by another); delete or correct it. An action of your own that
  nobody may do on purpose, as `manage_access` on records shared only with
  their parent, needs a `forbid` without a condition, and no `permit`; so does a
  field that nobody changes. A `forbid` with one takes from a `permit`: alone,
  the `permit` was forgotten. For "only while …", write
  `permit … "update.total" when { … }`, not `forbid … unless { … }`.

Declared properties go in `access.props.cedar`, as tagged `permit` policies:

```cedar
@never("viewers never delete projects")
@as("viewer")                     // fix the caller's role; "member" = no role
permit (principal, action == Action::"delete", resource is Project);

@always("archived projects change only through admins")
permit (principal, action == Action::"update", resource is Project)
when { resource.status != Status::"archived" || principal in resource.workspace.admin };
```

`@never`: no allowed request matches. `@always`: every allowed request on
that action meets the `when` condition. `action in [...]` proves it for each of
them; a bare `action` is refused. Write one for each rule the user states in
words.

## Tests

```toml
now = 1700000000

[fixtures]
Workspace = [{ id = 1, name = "Acme" }]
Human = [{ id = 10, name = "ada", tenant = 1 }, { id = 12, name = "cy", tenant = 1 }]
Membership = [
  { id = 1, workspace = 1, principal = "human:10", roles = ["admin"] },
  { id = 2, workspace = 1, principal = "human:12", roles = [] },
]
Project = [{ id = 100, workspace = 1, name = "Launch", owner = 10, members = [12], status = "active" }]

[[case]]
caller = "human:12"    # or "device:3"; "user:12" on Proton's own runtime
tenant = 1
model = "Project"
id = 100
action = "read"        # field = "budget" for a field decision
expect = true
why = "members read their projects"
```

References are ids, sets are lists of ids. Every case runs through Cedar,
Proton's evaluator and (with `--sql` / `--pg`) the generated SQL; all must
agree with `expect`. Before you fix a rule
that a check refuted, call `prove` with `keep` and the check's id: it writes the
counterexample as a case, which fails until the rule is right. Do the same with
`diff` for access that should not have changed.

Sample data is written the same way, in `seeds/NNNN_name.toml` (`[fixtures]`
and `[[grant]]`), for any database. Call `seeds` (or `atom seeds`) after a
change: it checks the files. When asked for data, add or change a seed file; do not write
SQL or a script that fills a database, whose rows the next reset wipes. The
person loads seeds with **Reset and reseed**. `seeds = true` at
the top of `access.tests.toml` makes the seeds' records fixtures too, ahead
of the file's own; an id both give one model is P0410. Cases then check the
demo data against the rules.

For more than a handful of records, write `[[generate]]` blocks in a seed file
instead of the records, never a script:

```toml
[[generate]]
model = "Order"
count = 5000                       # or { from = 1, to = 8 }
# each = "customer"                # count for each record this reference may name
[generate.fields]                  # only what must differ from what fits
customer = { role = "customer" }   # a member of the tenant with this role
status = ["open", "paid", "paid"]  # one of these
total = { from = 500, to = 90000 } # numbers, days (2026-01-31), or a set's size
note = { of = "{sentence}", share = 0.2 }
```

Order the blocks so that what a record points at comes first: tenants, callers,
`Membership` (`each = "principal"`, `roles = ["member", "admin"]`), then the
app's models. References stay in the tenant by themselves. Text may hold `{n}`,
`{i}`, `{first}`, `{last}`, `{adjective}`, `{noun}`, `{sentence}`,
`{paragraph}`, `{hex}`; a unique one needs `{n}`. Name enums and times to vary
them: a field with a default keeps it. Grants: `grant`, `resource`, `principal`
(models), `count` and `each = "resource"`. Keep the people to sign in as in
`[fixtures]`, by name, one in each role.

A rule about what people find ("nobody finds notes not shared with them")
is a list case: the ids a caller finds listing a model, optionally searching.
The evaluator checks it, and with `--sql` the list query itself does too.

```toml
[[list]]
caller = "user:12"
tenant = 1
model = "Project"
search = "launch"      # optional: every word, in a field marked @search
filters = [{ field = "status", op = "eq", value = "active" }]   # optional, as the list API takes them
expect = [100]         # every id found, in any order; [] for none
why = "members find their projects by name"
```

An operation is tested with a `[[call]]`, which Atom runs: see the guide
`operations`.

## Migrations

Tables reach the database through `migrations/<dialect>/NNNN_*.sql`. After a
schema change, call `migrate` with `write: true` and `draft: true` (or
`atom migrate . --draft --name "..."`). An open draft is brought up to date
instead of adding a file, so do this after each change; leave `finish` to the
person, or ask them when the change is done. Then read the file: `-- review:` lines are
changes Proton will not make on its own (dropping data, rebuilding a table);
decide them with the user. Remove each marker or rename it to `-- reviewed:`
after resolving it. You may edit migration files (indexes, column
types, data backfills); `atom test . --sql` (or `--pg`) runs the cases on the
tables they create. Put SQL that must outlive a squash (triggers, partial or
expression indexes) between `-- proton: keep` and `-- proton: end` lines; a
squash and a draft carry those blocks; a squash refuses other edits, and a
draft with others stops following the model. After editing migrations, call `check` with
`migrations: true` (or `atom check . --migrations`): the files must still
give the tables Cedar describes (columns, types, NULL, defaults, foreign keys,
unique and check constraints; indexes and extra nullable columns are free).
Fix drift with a new migration, not by editing one that may have run, and not
by changing the Cedar schema unless the user asks. Never put row filters or access checks in a migration;
access lives in the Cedar policies.

## Lists, indexes and the database

- `list` gives the SQL an API lists records with: readable records only,
  fields with read rules NULL where hidden, filters and sorts only on
  readable values, keyset paging, joined records under their own rule. A
  filter may follow references (`customer.region`, `project.workspace.plan`)
  and sets, where some member must match (`members` with `eq` an id: has
  that member; `is_null`: has none; `labels.name`), and `@reverse` sets of
  the records that reference this one (`tags.name`): each record on the way
  counts only where the caller may read it. Use it
  instead of hand-written list queries or several queries merged in the
  client; never filter or sort on a field the caller may not read.
- `advise` lists the indexes the rules lean on that the schema lacks; add
  them as `@indexes` on the entity (field names, tenant field first) and
  write a migration. `has` names an index on the field alone, which may be
  enough. On a large Postgres table in use, write it with
  `concurrent_indexes`, so building does not block writes. Under `search` it
  names callers whose names a search reads one by one: declare what it says
  (`@search name: String`) where there will be many. Under `repeated` it
  names conditions that many permits of a model ask for, with one `forbid` for
  each: use it, with whoever keeps access anyway in its `unless`, and `diff`.
- `rls` is the Postgres row-level security script, applied as the tables'
  owner. On Atom it lets one other login (`to`) read what the caller it names
  in `atom.caller` and `atom.tenant` may read; apply it again after a rule or
  model changed. On Proton alone the application sets `proton.caller`,
  `proton.caller_kind` and `proton.tenant`.
- `materialize` gives the access tables of `@materialize` models. Suggest
  `@materialize` only when a read rule's paths make lists slow (Studio's
  Explain lists, or deep references and member lists): it costs a refresh on
  every write.

## Annotating an existing Cedar schema or SQL tables

1. Pick the tenant (the organisation, workspace, clinic) and mark it
   `@tenant`; turn its roles into `Role` attributes with `@includes`.
2. Remove namespaces, `type` aliases and `action` declarations; inline common
   types; replace records with references to new entities.
3. Map storage: timestamps and money stored as integers get `@type`;
   user-entered strings get `@length`; natural keys get `@unique`; enum
   attributes become `entity X enum [...]` with a `@default`; columns used in
   filters get `@indexes`.
4. Many-to-many lists become `Set<Entity>` with `@through`.
5. Reuse the built-in callers (`Human` and `Device` on Atom, `User` and
   `Device` on Proton's own) instead of declaring your own person or machine
   model; extend them with the extra attributes.
6. Make every policy name its model with `resource is <Model>` and use the
   generated action names, then run the loop above.
