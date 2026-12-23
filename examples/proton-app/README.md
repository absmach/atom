# A Proton app on Atom

A Proton project to try an app on Atom: its models and who may do what with
them, written in Cedar. Proton compiles it into the tables and the SQL Atom
runs.

## The app

A marketplace for service businesses: hairdressers, nail studios, repairmen,
pet groomers. One `Marketplace` tenant holds every business, so visitors
search across all of them.

- **Providers** (business owners) open a business, list services (name,
  description, category, price, duration) and set their calendar: weekly
  `WorkingHours` and `TimeOff`.
- **Guests** browse and search businesses and services by name and category,
  book a free slot, cancel it up to 30 minutes before it starts, and rate and
  review services. A visitor needs no account: the first time they leave
  their contact info they become a guest (a `Human` with no password,
  confirmed by a code or link sent to that contact, holding the `member`
  role).
- **Admins** take down businesses and abusive reviews.

Left to the endpoints, not the policies: that a booking falls in working
hours and outside time off; a service's rating, the average of its reviews.

Two guests never get the same slot: `@no_overlap` on `Booking` has the
database refuse the second. Cancelling sets `cancelledAt`, which frees the
slot. An update rule holds before the change and after it, so the rules can
say both who may cancel and that a cancelled booking names who did.

## Layout

```text
schema/*.cedarschema  models, the tenant and its roles
schema/*.cedar        access policies
access.props.cedar    properties Proton proves about the policies (optional)
access.tests.toml     fixtures and expected decisions (optional)
```

## Working on it

Open it in Atom Studio, from the root of the repository:

```bash
make studio
```

## On Atom

`proton.toml` says the project is for Atom, so Studio and the CLI compile it
with Atom's built-in models: the callers `Human` (people) and `Device`, which
the project extends, and a `Membership` its test fixtures name. The `@tenant`
model is Atom's own `tenants`, and the roles it declares are the ones Atom
keeps on a membership.

`schema/core.cedarschema` and `schema/core.cedar` declare what Atom's own APIs
check in every app, as a new Proton app starts with: the platform, the
marketplace as the tenant, the callers' credentials and files. Platform
administrators (`atom-admin`) run the platform, the marketplace's admins run
it, and each caller manages its own credentials. So Atom starts the app in
production as it is, with no `ATOM_APP_STRICT=false`; `proton check` says what
an app leaves out, and `proton deploy` refuses it.

```bash
ATOM_APP_DIR=examples/proton-app cargo run
```

Atom installs the app's tables at startup and serves its models at
`POST /app/list`.

Signing in without a password, as the guests above would, is not an Atom flow
yet.
