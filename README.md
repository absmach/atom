# Atom

**The backend for your app, from a description of its records and who may touch them.**

You, or your coding agent, write down the models and the access rules. Atom is
then the whole backend: database, sign-in, tenants and roles, REST, GraphQL and
MCP, typed clients, events and files. It checks every read and write against
your rules, and [shows who gains access](#see-who-gains-access) before you ship a
change. Where a step needs code, write it [in TypeScript or Rust](#a-runtime-and-a-framework).

[Get started](#get-started) · [Product guide](docs/content/docs/index.mdx) · [Roadmap](product-docs/roadmap/MASTER-PLAN.md)

## Get started

### 1. Install

**Linux** (x86_64: Ubuntu 24.04, Debian 13, Fedora 40, or newer)

```bash
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh | sh -s -- --setup
```

**Windows**: the same, inside WSL 2. In PowerShell, run this, and then the Linux
line in the Ubuntu window that opens:

```powershell
wsl --install -d Ubuntu-24.04
```

**macOS**: there is no download yet, so this builds it, which takes a while. Start
[Docker Desktop](https://docs.docker.com/desktop/setup/install/mac-install/) first.

```bash
brew install z3 pkgconf rust node pnpm
git clone -b v2 https://github.com/absmach/atom && cd atom
make install dev
export PATH="$HOME/.local/bin:$PATH" ATOM_IMAGE=ghcr.io/absmach/atom:latest
cd ..
```

We test on Linux only. [What the installer does](proton/README.md#prebuilt-for-linux):
it asks before it adds Docker, Node.js or WebKitGTK, and puts `studio` and
`atom-studio` in `~/.local/bin`. If it added Docker, sign out and in once.

### 2. Make an app with your coding agent

Paste one of these. It installs the agent if you do not have it, makes a project,
and starts the agent on it. Change the last line to say what you want.

**Claude Code**

```bash
export PATH="$HOME/.local/bin:$PATH"
command -v claude >/dev/null || curl -fsSL https://claude.ai/install.sh | bash
studio new my-app && cd my-app &&
claude "Make this a library: members borrow books, and librarians manage them."
```

**Codex**

```bash
export PATH="$HOME/.local/bin:$PATH"
command -v codex >/dev/null || curl -fsSL https://chatgpt.com/codex/install.sh | sh
studio new my-app && cd my-app &&
codex "Make this a library: members borrow books, and librarians manage them."
```

**OpenCode**

```bash
export PATH="$HOME/.local/bin:$HOME/.opencode/bin:$PATH"
command -v opencode >/dev/null || curl -fsSL https://opencode.ai/install | bash
studio new my-app && cd my-app &&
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
studio run          # prints the address, and who can sign in
atom-studio .       # see and change it by hand; in a browser: studio serve .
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
deletes an item. `studio release --base HEAD` compares the rules themselves:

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

- **The rules hold for the code too.** It reads and writes as the person who called
  it. A rule can let the operation do what that person may not do alone, and
  Proton proves what follows from it.
- **All or nothing.** The writes, the events and the answer to a repeated request
  are kept together, or not at all. When someone else was first, Atom runs it again.
- **Its own settings.** `[settings]` in `proton.toml` names the environment
  variables the code gets, with their types. It sees no others, and Atom does not
  start while one is missing.
- **One call, everywhere.** `/app/execute`, GraphQL, MCP and the generated OpenAPI
  have it from the moment it is declared, with typed input.

Read [Your own code](docs/content/docs/guide/code.mdx), or open the example,
[a shop](examples/shop/) with the operation in both languages, and [equipment lending](examples/lending/).

## Run Atom from source

This runs Atom's built-in app, with no project of your own.

From a fresh v2 checkout with Rust, a C toolchain, protoc, OpenSSL and
the [host dependencies](docs/content/docs/quickstart.mdx), start the
built-in app on a disposable SQLite database.

```bash
cargo build --locked -p atom
(
  set -e
  atom="$PWD/target/debug/atom"
  cd "$(mktemp -d)"
  export DATABASE_URL=sqlite://atom.db
  export LISTEN_ADDR=127.0.0.1:8080 GRPC_ADDR=127.0.0.1:0
  export ADMIN_SECRET=local-only-Atom-1234
  export ATOM_KEY_ENCRYPTION_KEY="$(openssl rand -base64 32)"
  "$atom"
)
```

In a second terminal run `curl -fsS http://127.0.0.1:8080/health/ready`.
Look for `"status":"ok"`. Follow [your first authenticated request](docs/content/docs/quickstart.mdx#sign-in-and-discover-the-schema)
to sign in and list models. Ctrl+C stops the server. These credentials and
the temporary key are for this local run only.

With Docker instead, `make dev` builds Atom's image from the checkout and
`make up` starts it with PostgreSQL. Its console is at
<http://localhost:8080/console/>. Sign in as `admin` with `12345678`, from the
demo settings `make up` copies to `.env`, which are for local use only.

## Atom Studio

Edit the [booking project](examples/proton-app/), inspect its SQL, test
who can see each field and build a frontend. The searchable guide is under
**Guide** (the book icon) or **F1**.

[Install it](#1-install), then open it from the
desktop's menu, or with `atom-studio`. To remove it again:

```bash
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh | sh -s -- --uninstall
```

To build it from a checkout instead, with the
[build dependencies](proton/README.md#getting-started), run `make install`. A
Studio built from the checkout can be newer than the published Atom image, and
the app then says that the project does not compile. Build that image from the
checkout too, and have Studio use it:

```bash
make dev
ATOM_IMAGE=ghcr.io/absmach/atom:latest atom-studio .
```

## Coding agents

Atom has a plugin with four skills, **proton-new-app** (makes an app
from a sentence), **proton-cedar** (writes and fixes models and access rules),
**proton-operations** (writes code that runs in Atom, in TypeScript or Rust) and
**proton-backend** (connects a server of your own), and two MCP servers:

- **proton** works on the project in the current folder: it checks, proves
  and tests it. It runs the `studio` command, so [install it](#1-install) first and
  have `~/.local/bin` on your PATH.
- **atom** works on a running Atom, as the owner of the token in
  `ATOM_TOKEN`. [Mint one](docs/content/docs/operations/mcp.mdx#1-mint-a-token-for-the-agent)
  with only the scopes the agent needs. It is optional.

[Get started](#get-started) shows how to use them.

The plugin was called `proton@proton` before. If you have that one, remove it
first:

```bash
claude plugin uninstall proton@proton && claude plugin marketplace remove proton
codex plugin remove proton@proton && codex plugin marketplace remove proton
```

### Claude Code

```bash
claude plugin marketplace add absmach/atom
claude plugin install atom@absmach      # the skills and the proton MCP server
claude mcp add --scope user --transport http atom http://localhost:8080/mcp \
  --header 'Authorization: Bearer ${ATOM_TOKEN}'
```

### Codex

```bash
codex plugin marketplace add absmach/atom
codex plugin add atom@absmach           # the skills
codex mcp add proton -- studio mcp .
codex mcp add atom --url http://localhost:8080/mcp --bearer-token-env-var ATOM_TOKEN
```

### OpenCode

```bash
mkdir -p ~/.config/opencode/skills
ln -sfn ~/.local/share/proton/plugin/skills/* ~/.config/opencode/skills/
opencode mcp add --global proton -- studio mcp .
opencode mcp add --global atom --url http://localhost:8080/mcp \
  --header 'Authorization=Bearer {env:ATOM_TOKEN}'
```

### Pi

```bash
pi install ~/.local/share/proton/plugin # the skills
pi mcp add proton -- studio mcp .
pi mcp add atom --url http://localhost:8080/mcp --bearer-token-env-var ATOM_TOKEN
```

Studio's **Agents** pane needs none of this: it gives each agent the skills
and the proton server by itself.

## Make targets

| Target | What it does |
|---|---|
| `make release` | Builds the image of the newest release tag and pushes it to ghcr.io under its version |
| `make latest` | Builds the image of this checkout and pushes it as `ghcr.io/absmach/atom:latest` |
| `make dev` | Builds the same image unoptimized, which is faster, and does not push it |
| `make install` | Builds and installs Atom Studio and the CLI |
| `make clean` | Removes what the builds made |

The image holds all that runs in production: the server and its console.
Pushing needs `docker login ghcr.io`. `make` alone lists the other targets.

## Explore

- [Product guide](docs/content/docs/index.mdx) and [web documentation](https://www.absmach.eu/docs/atom/)
- [Proton CLI and Studio](proton/README.md) and [how Atom executes authorized SQL](docs/content/docs/architecture/proton.mdx)
- [REST](apidocs/openapi.yaml), [GraphQL](apidocs/graphql-schema.graphql), [MCP](docs/content/docs/operations/mcp.mdx) and [gRPC](apidocs/grpc-reference.md)
- [Build and test](docs/content/docs/development/build.mdx) and [deployment checklist](docs/content/docs/guide/deployment.mdx)
- [Priorities and acceptance tests](product-docs/roadmap/MASTER-PLAN.md) and [Supabase comparison](product-docs/roadmap/research/atom-vs-supabase-v2.md)
