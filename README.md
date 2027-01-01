<div align="center">

<img src="proton/atom-studio.svg" alt="Atom logo" width="120">

# Atom

**The backend for your app, from a description of its records and who may touch them.**

[Get started](#get-started) · [Documentation](https://www.absmach.eu/docs/atom/) · [Examples](examples/) · [Roadmap](product-docs/roadmap/MASTER-PLAN.md)

</div>

Atom is an open-source backend as a service, and a modern development environment
for building on it with coding agents. Tell your agent what the app should do: it
writes the models and access rules, Atom proves the rules and runs the backend.
You follow and change all of it in Atom Studio, and host it wherever you like.

```text
models + access rules  ──▶  check, prove, test  ──▶  running backend
```

- **Everything included.** Database (PostgreSQL or SQLite), sign-in, tenants and
  roles, events and files.
- **Ready to call.** REST, GraphQL, MCP and typed clients, for people, services
  and agents alike.
- **Access you can prove.** See [who gains access](#see-who-gains-access) before
  you ship a change.
- **Code where you need it.** Write it in [TypeScript or Rust](#a-runtime-and-a-framework).

## Get started

### 1. Install

**Linux** (x86_64: Ubuntu 24.04, Debian 13, Fedora 40, or newer) and **macOS**
(Apple silicon, with [Docker Desktop](https://docs.docker.com/desktop/setup/install/mac-install/) running)

```bash
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/install.sh | sh -s -- --setup
```

**Windows**: the same, inside WSL 2. In PowerShell, run this, and then the line
above in the Ubuntu window that opens:

```powershell
wsl --install -d Ubuntu-24.04
```

We test on Linux only. [The installer](proton/README.md#prebuilt-for-linux) asks
before it adds Docker, Node.js, TypeScript or WebKitGTK, and puts `atom` and
`atom-studio` in `~/.local/bin`. If it added Docker, sign out and in once.

The steps below need `v2.0.0-rc.5` or newer (`atom --version`). Studio offers a
newer release when it starts, and `atom update` installs one from a terminal. Both
close every open Studio, with the apps and agents that run in it. To remove Atom, run
the installer with `sh -s -- --uninstall`.

### 2. Make an app with your coding agent

Paste one of these. It installs the agent if you do not have it, makes a project,
and starts the agent on it. Change the last line to say what you want.

**Claude Code**

```bash
export PATH="$HOME/.local/bin:$PATH"
command -v claude >/dev/null || curl -fsSL https://claude.ai/install.sh | bash
atom new my-app && cd my-app &&
claude "Make this a library: members borrow books, and librarians manage them."
```

**Codex**

```bash
export PATH="$HOME/.local/bin:$PATH"
command -v codex >/dev/null || curl -fsSL https://chatgpt.com/codex/install.sh | sh
atom new my-app && cd my-app &&
codex "Make this a library: members borrow books, and librarians manage them."
```

**OpenCode**

```bash
export PATH="$HOME/.local/bin:$HOME/.opencode/bin:$PATH"
command -v opencode >/dev/null || curl -fsSL https://opencode.ai/install | bash
atom new my-app && cd my-app &&
opencode --prompt "Make this a library: members borrow books, and librarians manage them."
```

The agent asks you to sign in the first time. It then asks at most a few
questions and shows a short plan. Once you agree, it writes the models, access
rules, tests and sample data, proves the rules, and starts the app with a UI.
The project's `AGENTS.md` tells it how, so any other agent works too.

### 3. Run it, and see it

A new project works before any agent touches it: a team, its notes, two people
and a plain UI. In its folder:

```bash
atom run            # prints the address, and who can sign in
atom-studio .       # see and change it by hand; in a browser: atom serve .
```

To go on with the same agent from Studio, choose **My own terminal** in its
**Agents** pane, and tell the agent **Do what waits in Studio**. Atom's
[plugin](#coding-agents) gives an agent the same tools in any folder.

## See who gains access

In [the example shop](examples/shop/), only an admin deletes items. Say that
somebody, or their coding agent, adds one action to the rule for members:

```diff
-permit (principal, action in [Action::"read", Action::"reserve"], resource is Item)
+permit (principal, action in [Action::"read", Action::"reserve", Action::"delete"], resource is Item)
 when { principal in resource.shop.member };
```

All 7 access tests still pass, and so do all 131 proofs: none of them is about who
deletes an item. `atom release --base HEAD` compares the rules themselves:

```text
~ Item gained: some requests gained `delete` access  [diff.Item.delete.gained]
    for example: caller Agent#0 · member: true · roles: {"member"}

for a person to agree to:
  access to Item widened: some requests gained `delete` access

✓ access tests: 7 passed, on SQLite too
✓ proofs: 131 proved, 0 skipped

blocked 1 change to who may do what, or to what checks it, waits for a person to agree
```

A person who meant it runs it again with `--approve`, which covers this change and
no later one. The same holds for a check that was made weaker, and for code that a
rule trusts. Read [Verification](docs/content/docs/guide/verification.mdx).

## A runtime and a framework

| | As a runtime | As a framework |
|---|---|---|
| You write | Models, rules, and TypeScript where you need it | The same, and a Rust program |
| You run | The Atom image | Your own binary, with Atom inside |
| Good for | Most apps. Nothing to build | Libraries, heavy work, one binary of your own |

Both have one way to add code, the **operation**, so you can start with the first
and move one operation at a time to the second. Its callers notice nothing.

```ts
// operations/reserve.ts: take from the stock and make the reservation, or neither
export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, fail }, input) => {
  if (input.quantity <= 0n) fail("quantity must be more than 0")
  const item = await db.Item.get(target)
  if (item.stock < input.quantity) fail(`only ${item.stock} left`)
  await db.Item.update(target, { stock: { add: -input.quantity } }, item.version)
  return db.Reservation.create({
    item: target, owner: caller.id, quantity: input.quantity, total: item.price * input.quantity,
  })
}
```

```rust
// The same operation in Rust: this is the whole server
fn main() -> anyhow::Result<()> {
    Atom::new().operation("Item.reserve", reserve).run()
}
```

The rules hold for code too: it reads and writes as the person who called it,
and its writes happen all or not at all. A few lines in `proton.toml` have an
operation run by itself: some time after a write, or each day in every tenant.
That is a [job](docs/content/docs/guide/jobs.mdx), and it needs no queue and no
server. For a payment, mail or an AI, a
[function](docs/content/docs/guide/functions.mdx) calls the other service with the
secrets you give it alone, and a hook hears back from it. Work of minutes waits
for [a server of yours](docs/content/docs/guide/workers.mdx), which takes it from
Atom one job at a time. Read
[Your own code](docs/content/docs/guide/code.mdx), or open
[a shop](examples/shop/) and [equipment lending](examples/lending/).

## Coding agents

Atom has a plugin with four skills, **proton-new-app** (makes an app
from a sentence), **proton-cedar** (writes and fixes models and access rules),
**proton-operations** (writes code that runs in Atom, in TypeScript or Rust) and
**proton-backend** (connects a server of your own), and two MCP servers:

- **proton** works on the project in the current folder: it checks, proves
  and tests it. It runs the `atom` command, so [install it](#1-install) first and
  have `~/.local/bin` on your PATH.
- **atom** works on a running Atom, as the owner of the token in
  `ATOM_TOKEN`. [Mint one](docs/content/docs/operations/mcp.mdx#1-mint-a-token-for-the-agent)
  with only the scopes the agent needs. It is optional.

```bash
claude plugin marketplace add absmach/atom
claude plugin install atom@absmach      # the skills and the proton MCP server
claude mcp add --scope user --transport http atom http://localhost:8080/mcp \
  --header 'Authorization: Bearer ${ATOM_TOKEN}'
```

<details>
<summary>Codex, OpenCode and Pi</summary>

**Codex**

```bash
codex plugin marketplace add absmach/atom
codex plugin add atom@absmach           # the skills
codex mcp add proton -- atom mcp .
codex mcp add atom --url http://localhost:8080/mcp --bearer-token-env-var ATOM_TOKEN
```

**OpenCode**

```bash
mkdir -p ~/.config/opencode/skills
ln -sfn ~/.local/share/proton/plugin/skills/* ~/.config/opencode/skills/
opencode mcp add --global proton -- atom mcp .
opencode mcp add --global atom --url http://localhost:8080/mcp \
  --header 'Authorization=Bearer {env:ATOM_TOKEN}'
```

**Pi**

```bash
pi install ~/.local/share/proton/plugin # the skills
pi mcp add proton -- atom mcp .
pi mcp add atom --url http://localhost:8080/mcp --bearer-token-env-var ATOM_TOKEN
```

</details>

The skills only name a guide, which the agent reads from the `atom` you have
installed (`atom guide cedar`), so they fit its version. `atom update --agents`
updates the plugin in Claude Code and Codex, and asks first; for the others, run
their commands above again.

Studio's **Agents** pane needs none of this: it gives each agent the skills
and the proton server by itself.

## Explore

- [Run Atom from source](docs/content/docs/quickstart.mdx#start-a-disposable-server), [build and test](docs/content/docs/development/build.mdx) and [deployment checklist](docs/content/docs/guide/deployment.mdx)
- [Product guide](docs/content/docs/index.mdx), [Proton CLI and Studio](proton/README.md) and [how Atom executes authorized SQL](docs/content/docs/architecture/proton.mdx)
- [REST](apidocs/openapi.yaml), [GraphQL for your app](docs/content/docs/guide/graphql.mdx) and [for the rest](apidocs/graphql-schema.graphql), [MCP](docs/content/docs/operations/mcp.mdx) and [gRPC](apidocs/grpc-reference.md)
- [Priorities and acceptance tests](product-docs/roadmap/MASTER-PLAN.md) and [Supabase comparison](product-docs/roadmap/research/atom-vs-supabase-v2.md)

---

<div align="center">

Built by [Absmach](https://www.absmach.eu) · [Apache 2.0](LICENSE) · [Contact](mailto:info@absmach.eu)

</div>
