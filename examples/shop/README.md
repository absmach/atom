# A shop, with code of its own

A project whose customers take from the stock only by reserving. That is one
step with two writes and a price the customer may not choose, so it is an
*operation*: code that Atom runs in one transaction, under the rules.
[Your own code](../../docs/content/docs/guide/code.mdx) explains it.

The same operation is here twice, and `proton.toml` says which one runs:

| | Code | `handler` | Start it with |
|---|---|---|---|
| Atom as a runtime | [operations/reserve.ts](operations/reserve.ts) | `operations/reserve.ts#reserve` | `studio run examples/shop` |
| Atom as a framework | [server.rs](server.rs) | `native:Item.reserve` | your own binary: `cargo run -p atom --example shop` |

Everyone signs in with `atom-development` in `studio run`: Ana keeps the shop,
Ben and Cleo buy.

Nobody reserves more than 5 at a time. That number is a *setting*: `proton.toml`
declares it, and both versions of the code read it. To run with another, write
it in `examples/shop/.env` and `studio run` starts Atom again:

```sh
APP_MAX_PER_RESERVATION=2
```

```text
schema/access.cedar       who may reserve, and what only reserving may change
access.tests.toml         the same as questions, with their answers
access.props.cedar        what must hold whatever the rules become
operations/atom.d.ts      the types, which `studio check` writes from the models
```

`studio check` also checks the code against the types, if TypeScript is
installed: `npm install -g typescript`.

## Programs that call it

`[clients]` in `proton.toml` names a client in TypeScript and one in Go, which
`studio check` writes from the models. [clients/typescript/main.ts](clients/typescript/main.ts)
and [clients/go/main.go](clients/go/main.go) do the same with them: find what runs
out, change one item twice at once without losing either change, reserve, and
show what the rules refuse. With `studio run examples/shop` going, and the
address it prints:

```sh
node clients/typescript/main.ts http://localhost:8080
(cd clients/go && go run . http://localhost:8080)
```

[Typed clients](../../docs/content/docs/guide/clients.mdx) explains them.
