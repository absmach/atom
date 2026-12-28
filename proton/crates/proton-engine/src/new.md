# An Atom app

The models, access rules, tests and sample data of an app. `proton` compiles and
proves them; Atom runs them and is the whole backend: API, sign-in, database.

| Files | What they hold |
|---|---|
| `schema/*.cedarschema` | the models |
| `schema/*.cedar` | who may do what |
| `access.tests.toml`, `access.props.cedar` | cases with the expected answer; what must never happen |
| `seeds/*.toml` | sample data |
| `migrations/` | made by `proton migrate`, from the models |
| `operations/*.ts` | steps that need code, if any |
| `ui/` | the app's own UI: `proton ui prepare` makes a plain one that works, with an `AGENTS.md` of its own |

## Before you write

Read the guide for the task. Each is one page, for exactly this version:

- `proton guide new-app`: make an app from a sentence
- `proton guide cedar`: models, rules, tests, sample data
- `proton guide operations`: a step that reads and decides, or changes several records at once
- `proton guide backend`: a server of your own beside Atom

Where a guide names a tool, it is the command of that name: `check` is `proton check`, and
`ui_test` is `proton ui test`. With Proton's MCP server, use either.

## After each change

```bash
proton check     # compiles it, and brings the clients up to date
proton test      # the cases
proton prove     # the properties, for every caller and record
proton migrate   # when the models changed
proton ui prepare   # when the screens should follow the models
```

`proton run` starts the app and prints its address and who can sign in. It follows later changes.

A refuted proof comes with an example of who gets in. Fix the rule. Do not weaken a test or a
property to make it pass: ask the person when the rule was meant that way.
