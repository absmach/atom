# Vendored Neutron core

This crate is a copy of `neutron-core` from Neutron
(https://github.com/absmach/neutron, `crates/neutron-core`): the compiler that
reads a Neutron project (Cedar schema and policies) and turns a request and the
caller's context into SQL that Atom runs.

|            |                                                         |
| ---------- | ------------------------------------------------------- |
| Source     | https://github.com/absmach/neutron                      |
| Path       | `crates/neutron-core`, and `examples/` as `fixtures/`   |
| Pinned ref | the commit in `REF`                                     |

Neutron stays the source of truth. Its Studio, CLI and Z3 verifier are
authoring tools and never come into Atom.

## Why a copy

Neutron's repository uses SHA-256 object ids, which Cargo cannot fetch as a git
dependency, so Atom keeps a copy and checks it against a pinned commit.

## What differs from Neutron

Only what `scripts/neutron-sync.sh` does, mechanically, every time:

- `src/`, `tests/` and `prelude/` are Neutron's, formatted with rustfmt (Atom's
  CI checks formatting; Neutron does not).
- `fixtures/` is Neutron's `examples/`, and test paths to `../../examples`
  point at it.
- `Cargo.toml` is Atom's own, in its workspace style, with the same
  dependencies as Neutron's. The sync fails when Neutron's change.

Never edit the copy in Atom. A change goes to Neutron first.

## Syncing and checking

```bash
make neutron-sync    # copy Neutron's committed HEAD (NEUTRON=../neutron), record it in REF
make neutron-check   # fail if the copy differs from Neutron at REF
```

Both need a Neutron checkout. `check` rebuilds the copy from the commit in
`REF` and diffs it, so it also catches an edit made here by mistake.
