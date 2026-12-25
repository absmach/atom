# Atom

Atom runs applications whose data model and access rules are defined together.
Write the schema and policies in Cedar. Proton generates migrations and
authorized SQL for PostgreSQL or SQLite. Atom authenticates callers, resolves
tenant membership and serves the application from one Rust binary.

[Get started](docs/content/docs/quickstart.mdx) · [Product guide](docs/content/docs/index.mdx) · [Roadmap](product-docs/roadmap/MASTER-PLAN.md)

## Build an app with your coding agent

You need no Studio open for this. Install the tools once:

```bash
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh | sh -s -- --setup
```

It downloads `proton` and `atom-studio` into `~/.local/bin`, which has to be on
your PATH, and the Docker images that run an app. There is nothing to build. It
asks before it installs what the system lacks: Docker, Node.js and, on Linux,
WebKitGTK for Studio's window. The download is for Linux x86_64 with glibc 2.39 or
newer (Ubuntu 24.04, Debian 13, Fedora 40 and later) and for macOS on Apple
silicon. [More about the installer](proton/README.md#prebuilt-for-linux).

Give them to your agent, once ([OpenCode and Pi](#coding-agents) too):

```bash
# Claude Code
claude plugin marketplace add absmach/atom@v2
claude plugin install proton@proton

# Codex
codex plugin marketplace add absmach/atom@v2
codex plugin add proton@proton
codex mcp add proton -- proton mcp .
```

Start the agent in an empty folder:

```bash
mkdir my-library && cd my-library
claude              # or codex
```

Tell it what you want:

> Create an Atom app: a library where members borrow books and librarians
> manage them.

It asks a few questions and shows a plan. Once you agree, it writes the models,
access rules, tests, migrations and sample data, and proves the rules.

Open Studio on the folder whenever you want to see the app:

```bash
atom-studio .       # or in a browser: proton serve .
```

**Run** starts it, in Docker. For now that needs Linux x86_64: there is no Atom
image for Apple silicon yet.

To go on with the same agent, choose **My own terminal** in Studio's **Agents**
pane. What you ask for in Studio then waits until you tell the agent **Do what
waits in Studio**. If you would rather start in Studio, `atom-studio my-library`
asks the questions itself.

## Quick start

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

[Install it](#build-an-app-with-your-coding-agent), then open it from the
desktop's menu, or with `atom-studio`. To remove it again:

```bash
curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh | sh -s -- --uninstall
```

To build it from a checkout instead, with the
[build dependencies](proton/README.md#getting-started), run `make install`. A
Studio built from the checkout can be newer than the published Atom image, and
**Run** then says that the project does not compile. Build that image from the
checkout too, and have Studio use it:

```bash
make dev
ATOM_IMAGE=ghcr.io/absmach/atom:latest atom-studio .
```

## Coding agents

Atom has a plugin with two skills, **proton-new-app** (interviews you, then
builds an app) and **proton-cedar** (writes and fixes models and access
rules), and two MCP servers:

- **proton** works on the project in the current folder: it checks, proves
  and tests it. It runs the `proton` command, so [install Studio](#atom-studio)
  first and have `~/.local/bin` on your PATH.
- **atom** works on a running Atom, as the owner of the token in
  `ATOM_TOKEN`. [Mint one](docs/content/docs/operations/mcp.mdx#1-mint-a-token-for-the-agent)
  with only the scopes the agent needs. It is optional.

[Build an app with your coding agent](#build-an-app-with-your-coding-agent)
shows how to use them.

### Claude Code

```bash
claude plugin marketplace add absmach/atom@v2
claude plugin install proton@proton     # the skills and the proton MCP server
claude mcp add --scope user --transport http atom http://localhost:8080/mcp \
  --header 'Authorization: Bearer ${ATOM_TOKEN}'
```

### Codex

```bash
codex plugin marketplace add absmach/atom@v2
codex plugin add proton@proton          # the skills
codex mcp add proton -- proton mcp .
codex mcp add atom --url http://localhost:8080/mcp --bearer-token-env-var ATOM_TOKEN
```

### OpenCode

```bash
mkdir -p ~/.config/opencode/skills
ln -sfn ~/.local/share/proton/plugin/skills/* ~/.config/opencode/skills/
opencode mcp add --global proton -- proton mcp .
opencode mcp add --global atom --url http://localhost:8080/mcp \
  --header 'Authorization=Bearer {env:ATOM_TOKEN}'
```

### Pi

```bash
pi install ~/.local/share/proton/plugin # the skills
pi mcp add proton -- proton mcp .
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
