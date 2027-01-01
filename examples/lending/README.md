# Equipment lending

A company lends its equipment to the people who work there. They ask for an
item and a period; an admin approves or refuses. It is a larger example than
[the shop](../shop/): operations, a job, and loans that may not meet in time.

```sh
atom run examples/lending
```

Everyone signs in with `atom-development`: Ada and Al are Acme's admins, Mia and
Max borrow, and Bo belongs to another company.

| What it shows | Where |
|---|---|
| Two loans of an item never meet, however many are approved at once | `@no_overlap` in [schema/app.cedarschema](schema/app.cedarschema) |
| Approving makes the loan, marks the request and counts, or does nothing | [operations/decide.ts](operations/decide.ts) |
| Every night at 02:00 UTC, in each company, a job marks the loans that should be back, 50 at a time | `[jobs.mark_overdue]` in [proton.toml](proton.toml), [operations/overdue.ts](operations/overdue.ts) |
| Nobody approves their own request, or writes the count by hand | [schema/app.cedar](schema/app.cedar), [access.tests.toml](access.tests.toml) |
| What must hold whatever the rules become | [access.props.cedar](access.props.cedar) |
| Generated records: 60 more people and what they asked for | [seeds/0001_demo.toml](seeds/0001_demo.toml) |
