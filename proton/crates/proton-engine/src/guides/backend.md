# Atom behind your own server

A server in front of Atom keeps two things apart: Atom decides **who may do
what**, the server does the work. The models and rules are a Proton project
like any other (see the `cedar` guide). `check`, `prove` and `test` say nothing
about the server's own code. This guide is about that code.

**First: is a server needed?** A step on Atom's own records that has to be all or
nothing, or that sets a value the client may not choose, runs in Atom itself, as
an operation: read the `operations` guide.
A server is for other systems, work of minutes, files, and data of its own.

## 1. What Atom keeps

Keep a record in Atom when its rules decide something about it for the people
who use it. For each kind, ask: *which rule reads this record, or lists it for
somebody?*

| Atom | Your own database |
|---|---|
| tenants, members, roles, grants | leases, counters, caches |
| work that a record or the time starts (section 8) | work that only the server knows of |
| records people own, share or find by their rights | logs and history the server writes and reads itself |
| a setting that a rule reads | what must commit together with your own rows |

- A record that only the server reads and writes, after asking about its
  parent, gains nothing in Atom: its rules are never asked. It costs a request
  for each read, and the transaction it shared with your rows.
- Do not keep the same fact in both. Where a page needs a copy, one place
  decides and one function writes both.
- A rule may depend on something Atom cannot know, such as a paid plan. Write
  the **effective** value on the record (`sharing: Bool`) whenever it changes,
  and let the rule alone decide. Two checks in two places drift apart.

Write the split down before you write code, with the reason for each kind.

## 2. As whom to call

| | As the person | As a service |
|---|---|---|
| Token | theirs: see below where it comes from | the service's own |
| Atom decides | with the write, in one step | only what you ask, before you act |
| Good for | reads and writes a person makes | jobs, and work with no person present |

Prefer the person's token: Atom then checks what is written, and a forgotten
check in the server lets nobody in. A server that calls as a service can reach
everything, so **each** entry point must ask first. Put that in one module that
the rest of the code goes through.

Where the person's token comes from:

- **Your pages are on Atom's own domain:** they sign in with `POST /auth/login`,
  and the browser keeps the session in a cookie.
- **Your app is on another site, or is not yours alone to run:** send the person to Atom with
  OAuth, and never ask for their Atom password. Atom has to run with
  `ATOM_OAUTH_PROVIDER_ENABLED=true`, and be newer than 2.0.0-rc.7. Whoever
  manages the platform registers the app in the console, under **Sign-in apps**.
  Use an OpenID Connect library, not code of your own: it needs the issuer
  (Atom's address), the client ID and the secret, with PKCE on and `ES256` for ID
  tokens.
- Ask for the least: `openid` alone to know who it is (keep people by `sub`,
  not by email), `read` or `write` to act for them, or one action by name,
  `Order:read`. The person may allow less than you asked for: read `scope` in the
  answer.
- Such a token may do less than its person. Ask Atom with the token itself; an
  answer about the person (`subject_id`) can say yes to what the token may
  not. A server that checks tokens by itself finds the audience `<yours>#oauth`.
- Keep the refresh token on the server. It works once and brings the next one,
  so save that before you go on, and let one request at a time renew it: an old
  one that comes back ends the connection.
- To have the person sign in again first, send `prompt=login` and then check
  `auth_time` in the ID token: they can take the request apart in their browser.

A service needs an identity and rules of its own:

- an entity of kind `service` with a shared key or access token, and a platform
  role of its own name, both in the file that `ATOM_BOOTSTRAP_FILE` names. Do
  not use `atom-admin`;
- in the rules, `context.platform_roles.contains("shop-backend")` for exactly
  the actions the server takes, and `check_access` on the tenant (and on
  `Platform`, for people in no tenant) to ask about others;
- a property that the role does not reach further, as
  `@never("the backend does not read messages")`.

## 3. Which question to ask

| To know | Call |
|---|---|
| everything one person may do with one record: the buttons of a page | `POST /app/access` with `subject_id` |
| what they may do with each row of a list | `POST /app/list` with their token and `actions: ["update"]`: `allowed` has it by id |
| one action, for one person | `POST /authz/check` |
| a few, about different records or people | `POST /authz/check/bulk`, at most 20 |
| which records they may see: a list | `POST /authz/authorized-ids`, or `POST /app/list` with their token |
| how many, or a total, of what a person may see | `POST /app/summary` with their token: groups, sums and averages in one request |
| who may see this record: mentions, notices | `GET /app/holders` |
| the same thing about several tenants or records | one GraphQL request with an alias for each |

In TypeScript and Go, let Proton write the client: `[clients]` in `proton.toml`
with `go = "server/atom/atom.go"` or `typescript = "server/src/atom.ts"`, then
the `check` tool. It has this app's models as types, so a wrong field does not
compile, and it is written again when they change. For another language,
`atom openapi` writes the description of the app's API. An Atom that answers `/app/access` with a `subject_id` is newer than
2.0.0-rc.2; before it, send the actions with `/authz/check/bulk`.

- Aim at **one request for a page**, whatever the page holds. Ask when it
  opens, pass the answer to every part, and do not ask in a component or inside
  a loop. A request for each row is the usual mistake.
- Do not probe. A refused `/authz/check` is kept in the audit log as an attempt
  that was stopped; `/app/access` leaves none. Asking six questions to draw six
  buttons hides the real attempts.
- Count requests to Atom per page, and their time, before you optimise anything.

## 4. When to ask

- **Before a transaction, never inside one.** Atom is another machine. A
  question under a lock holds that lock, and a database connection, for as long
  as Atom takes to answer. A handful of those stop every page.
- The lock gives no safety here: access can change right after the answer,
  locked or not. Ask, then open the transaction, take the lock, and check what
  only your database knows. If the wait for the lock was long (over 5 seconds,
  say), roll back and ask again.
- Ask again for every change. For something read hundreds of times by one page,
  such as files of a preview, a **yes** may be remembered for a few seconds,
  per person, record and action. Say how long somebody who lost access keeps
  it. Never remember a **no**: the person was just given access and tries again.

## 5. No answer is not "no"

Three outcomes, never two:

| Atom said | The server does |
|---|---|
| yes | go on |
| no (403, or `allowed: false`) | "not allowed", or "not found" |
| nothing: a timeout, 5xx, no connection | 503, "try again". Not "forbidden", not an empty list, not a missing member |

- Proton's client has it as an error with the status 0. In code of your own, make
  the third one an error that cannot be mistaken for a value: an exception
  or a type of its own. A function that returns `[]` or `nil` when Atom is down
  turns an outage into "you have no projects".
- A 403 to the **service itself** means its rules are wrong, not the person's.
- Set a short timeout for questions. Repeat reads; do not repeat a write unless
  it is safe to. Stop calling for a few seconds after several failures.
- Work that runs for minutes keeps going through an outage and asks again; it
  stops only on a **no**.

## 6. Writing to two databases

Nothing commits in both at once. Choose which one is right when they differ,
and write that down.

- A new record of Atom's gets its id from Atom. So: note in your own database
  that one is being made, create it in Atom, then insert your row and delete
  the note in one transaction. A sweep looks at notes older than an hour and
  deletes what was made then and has no row.
- Do not sweep by "in Atom but not in my database" alone: after restoring your
  database from a backup, that deletes everything newer than the backup.
- Delete in Atom first when access must end at once, and make both deletes
  repeatable.
- Several writes to Atom that belong together go in one `POST /app/write`.
- Send each write with a `retry_key` of your own (the id of your job or note; in
  Proton's client `retryKey` or `atom.RetryKey`),
  and send the same again when no answer came. Atom makes it once and answers
  as before, for a day. A server that calls Atom then needs no search for
  what it may have written twice.
- Take from a number with `{"left": {"add": -1}}` in an update, and let
  `@check("left >= 0")` hold it. Do not read it, subtract and write it back.
- `@unique`, `@once`, `@check` and `@no_overlap` hold for two servers at the
  same moment. A check in the server followed by a write does not.
- Back up both databases for the same moment, and restore them together.

## 7. Running it beside Atom

Your server, and what it needs (Redis, a broker, a database of its own), go in
`compose.yaml` beside `proton.toml`, a Docker Compose file that `atom run`,
Studio's **Run** and `atom deploy` all start with the app. Do not write a
script that starts them.

- Reach Atom at `http://atom:8080`, or gRPC at `atom:8081`, by name. Do not add
  Atom, its PostgreSQL or the UI as services: `atom` and `web` in the file only
  add settings and files to those two.
- Keys and passwords of other systems are your server's own variables. The
  `[settings]` of `proton.toml` are for the app's operations, and hold no secrets.
- Pass the UI's development server the address of yours under `web`, and proxy
  to it there.
- Publish ports on `127.0.0.1` only, and give a service no more of the machine
  than it needs. While the app runs in Studio, each change to the file runs at
  once: finish it before you save it, and tell the person what it adds.
  `atom run` waits for them to agree, with `--accept-services`.

## 8. Do the app's jobs

Work of minutes, or with a library, that follows a write or comes at a time: do not poll a list for it, and do not add
a queue. Atom keeps it as a job, in `proton.toml`:

```toml
[jobs.render_report]
after = "Report.create"     # or every and at, or jobs.enqueue in an operation: see the operations guide
on = "Report"               # the record it is for, in place of `run`
role = "report-worker"      # the platform role of who may take it
```

- The server calls as an account of its own that holds this platform role. The role lets it take the job, and the rules
  say what it may do: `context.platform_roles.contains("report-worker")` for `read` and for each write. Its token needs
  `read` on the model in all tenants.
- Proton's client does the rest. In TypeScript:

  ```ts
  await atom.work({
    async render_report(job) {
      const report = await job.atom.get("Report", job.id)
      if (!report || report.state === "done") return      // look first: much can have changed
      const url = await draw(report, job.signal)          // stop when it is aborted
      await job.atom.update("Report", job.id, { state: "done", url }, { retryKey: job.run })
    },
  }, { atOnce: 4, signal })
  ```

  In Go: `client.Work(ctx, atom.JobHandlers{RenderReport: func(ctx, job *atom.TakenJob) error {…}}, atom.WorkOptions{AtOnce: 4})`.
- A function that returns is done. One that throws is tried again for a day. `throw new GiveUp("why")`, in Go
  `return atom.GiveUp(err)`, leaves it to a person, in `GET /app/jobs?failed=true`.
- **It can run twice**: a server may stop after the work, before it said so. Write with `job.atom` and `retryKey: job.run`,
  send `job.run` to other services as their idempotency key, and name a file after its record.
  For multiple writes, use a distinct stable key per step, such as `${job.run}:publish`. Reuse it when another worker
  takes over or someone retries the same run.
- In another language: `POST /app/jobs/take` with `{"jobs": ["render_report"], "wait": 20}`, `keep` each 30 seconds,
  then `done` or `fail`, each with the `claim` that came with the job. Send the claim as the header `atom-job` with each
  write for the job. A `409` says that the job is not yours any more, or its record is deleted: stop. A job that deletes
  its record does that last.
- A job that only changes records or calls a service needs no server: give it `run`, an operation or a function.

## 9. Testing

- Test the rules in the project (`access.tests.toml`), not again in the server.
- A stand-in for Atom in the server's tests must not become a second set of
  rules that differs. Write one list of cases and run it against the stand-in
  **and** against a real Atom with this project.
- Let the stand-in fail when it is asked inside a transaction, and let a test
  switch it off to see section 5.
- Try with real Atom: two people at once, a person removed while a page is
  open, Atom stopped and started again, a server killed in the middle of a job.

## Moving an existing server to Atom

1. Read the code and the SQL. List every place that decides access: role
   comparisons, `WHERE owner_id =`, middleware, admin flags. Say where each is.
2. Write what they do **today** as cases in `access.tests.toml`, with the person
   confirming them. Where two places disagree, ask which is right.
3. Decide the split of section 1, then write the models and rules, and prove
   them. Show the person any case whose answer changes.
4. Put one access module in the server and route every place from step 1
   through it. Search again for what is left.
5. Move one kind at a time, and delete the old check in the same change. Two
   checks that both seem to decide are worse than either.
6. Measure requests and page times before and after, and report both.
