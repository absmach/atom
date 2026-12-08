# A Neutron app on Atom

A Neutron project to try an app on Atom: its models and who may do what with
them, written in Cedar. Neutron compiles it into the tables and the SQL Atom
runs.

## Layout

```text
schema/*.cedarschema  models, the tenant and its roles
schema/*.cedar        access policies
access.props.cedar    properties Neutron proves about the policies (optional)
access.tests.toml     fixtures and expected decisions (optional)
```

## Working on it

Open it in Neutron Studio, from a Neutron checkout next to this one:

```bash
cd ../neutron
make run PROJECT=../atom/examples/neutron-app
```

## On Atom

Atom brings its own models, which an app's models can reference: `Tenant`
(Atom's tenants, with the roles `admin` and `member`), and the callers `Human`
and `Device`. They are in `crates/atom-app/project/`.

Not yet:

- Studio compiles for Neutron's own runtime, whose built-in `User` and
  `Device` differ from Atom's; it does not compile for Atom yet.
- Atom does not load this folder yet. It runs only its own project.
