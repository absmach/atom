# An Atom app

The models, access rules, tests and sample data of an app. `atom` compiles and
proves them; Atom runs them and is the whole backend: API, sign-in, database.

| Files | What they hold |
|---|---|
| `schema/*.cedarschema` | the models |
| `schema/*.cedar` | who may do what |
| `access.tests.toml`, `access.props.cedar` | cases with the expected answer; what must never happen |
| `seeds/*.toml` | sample data |
| `migrations/` | made by `atom migrate`, from the models |
| `operations/*.ts` | steps that need code, if any |
| `ui/` | the app's own UI: `atom ui prepare` makes a plain one that works, with an `AGENTS.md` of its own |

## To make another app of it

While this is the example, a team's notes, and nobody changed it, start over right here:
`atom new . --tenant Library`, with your own name for the tenant. That takes the example away
and writes what every app needs. It touches nothing once a file of the example was changed.

## Before you write

Read the guide for the task. Each is one page, for exactly this version:

- `atom guide new-app`: make an app from a sentence
- `atom guide cedar`: models, rules, tests, sample data
- `atom guide operations`: a step that reads and decides, or changes several records at once
- `atom guide backend`: a server of your own beside Atom
- `atom guide cloud`: when and how to commit the code, and push it to Atom Cloud

Where a guide names a tool, it is the command of that name: `check` is `atom check`, and
`ui_test` is `atom ui test`. With Proton's MCP server, use either.

## After each change

```bash
atom check       # compiles it, and brings the clients up to date
atom test        # the cases
atom prove       # the properties, for every caller and record
atom migrate     # when the models changed
atom ui prepare     # when the screens should follow the models
```

`atom run` starts the app and prints its address and who can sign in. It follows later changes.

A refuted proof comes with an example of who gets in. Fix the rule. Do not weaken a test or a
property to make it pass: ask the person when the rule was meant that way.

## Save it

Commit each piece of work once it is whole and the checks above pass, in a commit of its own,
and push it when the project is connected to Atom Cloud: `atom guide cloud` says how, and
`atom cloud status` whether it is. Ask first where the person or a rule of theirs wants that.
Do not publish, and never push with `--force`.
