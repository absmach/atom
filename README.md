# Atom

Atom runs applications whose data model and access rules are defined together.
Write the schema and policies in Cedar. Proton generates migrations and
authorized SQL for PostgreSQL or SQLite. Atom authenticates callers, resolves
tenant membership and serves the application from one Rust binary.

[Get started](docs/content/docs/quickstart.mdx) · [Product guide](docs/content/docs/index.mdx) · [Roadmap](product-docs/roadmap/MASTER-PLAN.md)

## Quick start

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

## Proton Studio

Edit the [booking project](examples/proton-app/), inspect its SQL, test
who can see each field and build a frontend. The current source build
includes the searchable guide under **Docs** or **F1**. The prebuilt RC
predates that feature. Running an app also requires an [Atom server](docs/content/docs/guide/studio.mdx#start-the-runtime).

<details>
<summary>Install Studio on Linux x86_64</summary>

### Linux dependencies

The prebuilt x86_64 archive includes Studio, the Proton CLI, and Z3. You
don't need Rust or a separate Z3 installation.

Studio requires glibc 2.39 or newer, an X11 or Wayland desktop, XCB,
xkbcommon with X11 support, and a Vulkan loader with a working GPU driver.
Run the commands for your distribution to install the runtime libraries
and the optional `vulkaninfo` diagnostic tool.

**Ubuntu 24.04+ or Debian 13+**

```bash
sudo apt update
sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 vulkan-tools
```

**Fedora 40+**

```bash
sudo dnf install libxcb libxkbcommon libxkbcommon-x11 libwayland-client vulkan-loader vulkan-tools
```

**Arch Linux**

```bash
sudo pacman -S --needed libxcb libxkbcommon libxkbcommon-x11 wayland vulkan-icd-loader vulkan-tools
```

Run `vulkaninfo --summary` from your desktop session. If your GPU isn't
listed, install the Vulkan driver for your GPU using your distribution's
driver instructions.

### Install and launch Studio

After installing the libraries above, paste this
block into a terminal. It uses `curl` to fetch the installer and the
[Proton 2.0.0-rc.1 release](https://github.com/absmach/atom/releases/tag/proton-v2.0.0-rc.1),
checks the archive with `sha256sum`, installs into `~/.local`, and opens Studio.

```bash
(
  set -e
  installer="$HOME/.local/share/proton/install.sh"
  mkdir -p "$(dirname "$installer")"
  curl -fsSL https://raw.githubusercontent.com/absmach/atom/v2/proton/install.sh -o "$installer"
  sh "$installer" --download
  ~/.local/bin/proton-studio
)
```

To open Studio again, use the desktop application menu or run
`~/.local/bin/proton-studio`. To remove Studio, the CLI, and the bundled plugin,
run the following command.

```bash
sh ~/.local/share/proton/install.sh --uninstall
```

See the [Proton README](proton/README.md) for Studio usage and source builds.

</details>

## Explore

- [Product guide](docs/content/docs/index.mdx) and [web documentation](https://www.absmach.eu/docs/atom/)
- [Proton CLI and Studio](proton/README.md) and [how Atom executes authorized SQL](docs/content/docs/architecture/proton.mdx)
- [REST](apidocs/openapi.yaml), [GraphQL](apidocs/graphql-schema.graphql), [MCP](docs/content/docs/operations/mcp.mdx) and [gRPC](apidocs/grpc-reference.md)
- [Build and test](docs/content/docs/development/build.mdx) and [deployment checklist](docs/content/docs/guide/deployment.mdx)
- [Priorities and acceptance tests](product-docs/roadmap/MASTER-PLAN.md) and [Supabase comparison](product-docs/roadmap/research/atom-vs-supabase-v2.md)
