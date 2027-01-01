---
name: proton-operations
description: Write code of an app's own that runs inside Atom, as a named operation in TypeScript (operations/*.ts) or Rust - decide whether a step needs one at all, declare it in proton.toml, give it the two access rules it needs, write it against the generated types, check it and try it on a running Atom. Use when a step reads and then decides, changes several records that must all hold or none, computes a value the client may not choose (a price, a total, a status), when something has to happen later, every night or after another write (a job, [jobs] in proton.toml), when the app calls another service or hears from one (a payment, mail, an AI, a webhook: [functions] and [hooks]), or when moving an operation from TypeScript to Rust.
---

# Operations: an app's own code in Atom

The guide comes with the installed program, so that it fits the version you work with. Read it
first, whole, and follow it: call the `guide` tool of the proton MCP server with
`{"name": "operations"}`, or run `atom guide operations`.

Without either, stop and say that Atom Studio has to be installed:
https://github.com/absmach/atom#1-install. Do not go on from memory.
