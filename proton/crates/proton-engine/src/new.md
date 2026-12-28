# An Atom app

The models, access rules, tests and sample data of an app. `studio` compiles and
proves them; Atom runs them and is the whole backend: API, sign-in, database.

| Files | What they hold |
|---|---|
| `schema/*.cedarschema` | the models |
| `schema/*.cedar` | who may do what |
| `access.tests.toml`, `access.props.cedar` | cases with the expected answer; what must never happen |
| `seeds/*.toml` | sample data |
| `migrations/` | made by `studio migrate`, from the models |
| `operations/*.ts` | steps that need code, if any |
| `ui/` | the app's own UI: `studio ui prepare` makes a plain one that works, with an `AGENTS.md` of its own |

## To make another app of it

While this is the example, a team's notes, and nobody changed it, start over right here:
`studio new . --tenant Library`, with your own name for the tenant. That takes the example away
and writes what every app needs. It touches nothing once a file of the example was changed.

## Before you write

Read the guide for the task. Each is one page, for exactly this version:

- `studio guide new-app`: make an app from a sentence
- `studio guide cedar`: models, rules, tests, sample data
- `studio guide operations`: a step that reads and decides, or changes several records at once
- `studio guide backend`: a server of your own beside Atom

Where a guide names a tool, it is the command of that name: `check` is `studio check`, and
`ui_test` is `studio ui test`. With Proton's MCP server, use either.

## After each change

```bash
studio check     # compiles it, and brings the clients up to date
studio test      # the cases
studio prove     # the properties, for every caller and record
studio migrate   # when the models changed
studio ui prepare   # when the screens should follow the models
```

`studio run` starts the app and prints its address and who can sign in. It follows later changes.

A refuted proof comes with an example of who gets in. Fix the rule. Do not weaken a test or a
property to make it pass: ask the person when the rule was meant that way.
