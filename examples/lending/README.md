# Equipment lending

A company lends its equipment to the people who work there. They ask for an
item and a period; an admin approves or refuses. It is a larger example than
[the shop](../shop/): two operations, and loans that may not meet in time.

```sh
proton run examples/lending
```

Everyone signs in with `atom-development`: Ada and Al are Acme's admins, Mia and
Max borrow, and Bo belongs to another company.

| What it shows | Where |
|---|---|
| Two loans of an item never meet, however many are approved at once | `@no_overlap` in [schema/app.cedarschema](schema/app.cedarschema) |
| Approving makes the loan, marks the request and counts, or does nothing | [operations/decide.ts](operations/decide.ts) |
| Nobody approves their own request, or writes the count by hand | [schema/app.cedar](schema/app.cedar), [access.tests.toml](access.tests.toml) |
| What must hold whatever the rules become | [access.props.cedar](access.props.cedar) |
| Generated records: 60 more people and what they asked for | [seeds/0001_demo.toml](seeds/0001_demo.toml) |
