# Changes

What a release changes for those who use Atom, newest first. The section of a version is the text of its
release on GitHub.

## Not released yet

### Faster

- On Debian and Ubuntu, the setup takes Node.js from nodejs.org into the folder that `atom` is in. Their own package brought
  hundreds of others, and on Ubuntu 24.04 a version that is too old for an app's UI.

## 2.0.0-rc.9

There is no release 2.0.0-rc.8: a test failed for its tag, so nothing was published.

### When you upgrade

- **Make a backup first.** An older Atom does not start on a database that this one has upgraded.
- **Change how you back up SQLite**, if you took the command from the guide. Beside an app in use, `.backup` alone starts over with
  each write and may never end. In a transaction that reads first it ends:
  `sqlite3 atom.db "BEGIN" "SELECT 1 FROM tenants LIMIT 1" ".backup 'copy.db'"`.
- **`POST /app/execute` answers with `{"result": …}`**, no longer with `{"id": …}`. For an operation whose `result` is a model it
  is the id. Write the typed clients again with `atom check`. `execute` in them still gives that id.
  The event `app.operation.execute` and its entry in the history name the `records` written, and no longer the `result`.
- An access token with scopes can no longer accept or decline an invitation. That takes the person, signed in.
- An access token with scopes no longer reads what is its owner's own but no record: their invitations, their
  access tokens, their sessions and their platform roles. It reads a tenant only with a scope for that, `Tenant:read`, also one its owner is in.
- Studio runs a project's `compose.yaml` with the app, and each change to it, without asking first. Read the file before
  you run a project that is not yours. `atom run` still asks for `--accept-services`.
- The scopes of an access token never include `manage_access`, on any model. It was allowed on models that nobody
  could be given a grant on, where it did nothing.
- A tenant with more than one role that no other role includes needs `@creator` on the one that whoever starts a tenant
  gets, usually `@creator admin: Role`. `atom check` says so (`P0175`). In return, no role has to be called `admin`.
- Making an invitation whose email cannot be sent answers 201 with `mailed: false`, no longer an error: the invitation
  was there all along. Inviting again sends another.
- A tenant's name and alias follow the rules of their own, `update.name` and `update.alias`, in Atom's tenant API too. A
  `forbid` on one of them did nothing there. Whoever may `manage_platform` still changes both.
- A rule that permits `delete` on the tenant now lets those people delete it, with `DELETE /tenants/{id}` and
  `deleteTenant`. Only `manage_platform` did until now, and still does. Check whom your rules give `delete` there. Nobody
  else brings a deleted tenant back.
- A `retry_key` sent again with a token that is for something else answers 409. It gave the answer that the first token had got.

### New

- **Jobs.** Atom runs an operation later: after a record is created or another operation ran, at once or after a delay;
  every night in each tenant; or when your code says so with `jobs.enqueue` and `jobs.schedule`. Declare it under
  `[jobs]` in `proton.toml`, and name its platform role in the rules. No queue or broker to set up. What fails is tried
  again, and is under **Jobs** in the console, with the reason. Jobs run in the order of their time, so many of one tenant
  hold up those of others. See the guide, *Jobs*.
- **Jobs for your own server.** With `on = "Report"` in place of `run`, a job waits for a server of yours: work of
  minutes, or with a library. Atom gives each to one server at a time, and to another when that one stops. The clients in
  TypeScript and Go do the rest: `atom.work({ render_report: async (job) => … })`. Other languages have four calls. See
  the guide, *Jobs for your own server*.
- **Functions and hooks.** The app's own code can call other services: take a payment, send mail, ask an AI. A
  function is called as an operation is, or by a job, and `[functions]` in `proton.toml` names the only hosts and secrets it
  gets. A hook, under `[hooks]`, is what another service calls, at `/app/hooks/<name>`. Both write through operations, and
  `atom release` has a person agree to each new host, secret and hook. See the guide, *Functions and hooks*.
- **Sign in with Atom.** Atom can be the OAuth 2.1 and OpenID Connect provider of other apps: Claude and other agents
  connect to `/mcp` with a sign-in in the browser instead of a token, and people sign in to your other apps with
  their account here. They see what an app asks for, can give it less, and disconnect it on their profile. Off by default:
  `ATOM_OAUTH_PROVIDER_ENABLED=true`.
- **Atom Cloud keeps the code.** `atom login` signs you in in your browser, and `atom cloud connect` keeps a project's
  code in an app's repository there: `git push` and `git pull` then work without a password. In Studio, commit and push
  under **App → Before a release**. A coding agent has the tools `code`, `commit` and `push`, and a guide that says when to use them.
- The file that `ATOM_BOOTSTRAP_FILE` names can register apps that people sign in to, under `oauth_clients`.
- The list of access tokens takes `connected`: only the apps their owner let in, or only the other tokens.
- **Rules can tell apart what happens to a member.** Declare `context: { change: String, role: String }` on
  `manage_members`, and your rules see whether somebody is invited, added, removed, given a role or leaves, and which
  role it is about. So admins can manage only those below them, and members can see each other and leave. An app that
  does not declare it works as before.
- **`@keep_one` on a role** keeps a tenant from losing its last member with it: `@keep_one owner: Role`. Leaving, being
  removed or getting a lower role then answers 409.
- `memberships` also gives the `name` and `kind` of each member, and an invitation the name and alias of its tenant.
  `tenants()` of the typed clients gives the `alias` too.
- **A list says what may be done with each record.** `actions: ["update", "delete"]` in `/app/list` answers with
  `allowed`, by the id of each record, so that the buttons of a list no longer take a request for each row. A write
  is still checked when it comes. In MCP and the typed clients too. In an app's GraphQL, each record has
  `allowed(actions: [UPDATE, DELETE])`, also a related one.
- **A list brings who is in a set.** `sets: ["tags"]` in `/app/list`, `/app/get` and `related` gives each record the ids
  of the members, 100 of each set at most.
- **Tests call your operations.** A `[[call]]` in `access.tests.toml` says who calls what, and what comes of it: the
  refusal and its words, or the records afterwards. `atom test` has Atom itself run them, in Docker, and keeps
  nothing. Where Atom cannot make the calls `atom test` fails, and `--no-calls` leaves them out. `atom release` waits for
  them, and names the operations that no test calls.
  [How](docs/content/docs/guide/verification.mdx#call-an-operation)
- **An operation answers with what you declare.** `result = { reservation = "Reservation", remaining = "Long" }` gives
  several values, and `result = "Long"` one. REST, GraphQL, MCP and the typed clients have their types, and a call
  sent again under its `retry_key` gets the same answer. [How](docs/content/docs/guide/code.mdx#declare-it)
- **Operations count in the database.** `exists`, `count` and `summary` beside `list`, with what the operation wrote so
  far, and without the records that its caller may not read.
- `atom advise` also names references without an index, and indexes that can go. `atom completions` completes the commands
  in bash, fish and zsh.

### Faster

- `atom ui test` opens three screens at once. Two of them can run at the same time.
- A new UI installs faster: it comes with a lockfile, and npm's downloads are kept for the next project.
- After a change to a rule, `atom run` and Studio start Atom's container again instead of making a new one, unless
  `atom` in `compose.yaml` waits for other services.
- Atom keeps twelve indexes less, which others covered, and deletes sessions, sign-ins and codes sent by email
  a day after they ran out.
- Writers to SQLite take turns. Beside others that write without a pause one waited up to 5.6 seconds. Now the
  longest wait that we measured is 0.2 seconds.
  With 16 clients, creates went from about 120 to 185 a second. A request that gets no connection in time answers 503, no longer 500.
- An open connection takes 3.5 MB less.

### Fixed

- The console went back to the page it came from, instead of letting you sign in as someone else, when that page had
  asked for it.
- Studio reads `compose.yaml` in the project's folder. `${PWD}` in it, and the `PWD` of an agent, were the folder
  that Studio was started in.
- An update right after another one could be refused, as if that one was still running.

## 2.0.0-rc.7

### When you upgrade

- **Atom's GraphQL, `/graphql`:** a variable that you do not send now leaves a value as it is. To clear an
  alias or an external id, send `null`.
- **Both GraphQL endpoints** refuse a mutation that is there twice under one name in the answer. To make it
  twice, give one an alias.
- **Your app's GraphQL, `/app/graphql`:** one request brings 10,000 records at most, all of its fields together.
  It was 10,000 for each field.
- **Deployments:** run `atom deploy` again, so that Docker Compose starts Atom anew whenever your app changes.
- `atom check` refuses two fields that want one column, such as `author: Human` and `authorId: String`. Their
  migration could not run before either.
- `atom update --yes` asks nothing from this version on. An update from rc.6 may still leave the plugin of your
  coding agents as it is: `atom update --agents` updates it.

### Fixed

- A mutation in two fragments of one request could write twice.
- A variable that was not sent cleared the stored value, over both GraphQL endpoints.
- After a change to a rule or to the code of an operation, `atom deploy` left Atom running with the old one.
- An operation got no `null` over GraphQL, so a retry key took one call over REST and GraphQL for two. It could not
  have an input named `revision`.
- Over an app's GraphQL, a relation under two aliases was refused, and so was one value where a filter takes a
  list. Names that differ only in capitals, such as `Item.reserve` and `Item.Reserve`, kept the schema from being
  made.
- Studio called an operation again under a new key when its inputs were typed in another order.
- Studio's Access page left out what some roles may do, and did not say who is excepted from what everyone may.
- **New project** changed files of a project that was there already, before it refused the folder.
- Two updates of one installation could run at once.

### New

- Studio starts a new project from its menu, searches the Access page, shows users and logs in tabs, shows how far an
  update is, and opens with its logo.
- `atom deploy` names the version of your app, and `/health/ready` and the console say which one runs.
- `atom release --for postgres` says whether the app is ready for `atom deploy`.
- The guide says how long a backup may take before a file can be missing from it.
