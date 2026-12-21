# Atom

Atom is a lightweight identity and authorization service for cloud-native and
edge systems. It provides authentication, multi-tenant authorization, audit,
and managed PKI from one Rust binary backed by PostgreSQL or SQLite.

Atom is built for the [Magistrala](https://github.com/absmach/magistrala) IoT
platform, but its APIs and authorization model are product-neutral.

## Features

- Entity identities for people, devices, services, workloads, and applications
- Password, shared-key, access-token, OAuth/OIDC, and certificate authentication
- Online RBAC and ABAC decisions with deny-overrides-allow semantics
- Tenant, object, object-type, group, and platform authorization scopes
- GraphQL management API and gRPC runtime APIs
- [MCP server](docs/content/docs/operations/mcp.mdx) so AI agents can query and manage access with a scoped token
- Certificate issuance, renewal, revocation, CRL, OCSP, and EST enrollment
- Transactional domain-event outbox and persisted audit trail
- [File storage](docs/content/docs/operations/file-storage.mdx) for resources, over local disk, S3-compatible, GCS or Azure object stores
- Optional Redis acceleration without caching authorization decisions
- Health, readiness, metrics, rate limiting, and graceful shutdown
- [Stateless deployment](docs/content/docs/operations/stateless.mdx) with external PostgreSQL
- [SQLite deployment](docs/content/docs/operations/sqlite.mdx) for one process on local storage

## Documentation

The complete documentation is available at
[absmach.eu/docs/atom](https://www.absmach.eu/docs/atom/).

- [Quick start](https://www.absmach.eu/docs/atom/quickstart/)
- [Architecture](https://www.absmach.eu/docs/atom/architecture/)
- [Authentication](https://www.absmach.eu/docs/atom/authentication/)
- [Access control](https://www.absmach.eu/docs/atom/access-control/)
- [Operations](https://www.absmach.eu/docs/atom/operations/)
- [API endpoints](https://www.absmach.eu/docs/atom/endpoints/)

Machine-readable and generated API contracts are kept in [`apidocs`](apidocs).
The documentation website source is in [`docs`](docs).

## Quick start

Requirements:

- Docker with Compose support
- GNU Make

Start PostgreSQL, Atom, and the Atom UI:

```bash
make up
```

On first use, `make up` creates `.env` from `.env.example` and starts the local
stack with development-only credentials.

| Service | URL |
| --- | --- |
| Atom UI | <http://localhost:3005> |
| GraphQL | <http://localhost:8080/graphql> |
| Readiness | <http://localhost:8080/health/ready> |
| gRPC | `localhost:8081` |

The demo administrator credentials are:

```text
identifier: admin
secret: 12345678
```

These defaults are for local development only. Replace every secret and
encryption key before using Atom in a shared or production environment.

Stop the stack with:

```bash
make down
```

See the [quick-start guide](https://www.absmach.eu/docs/atom/quickstart/) for
host development, certificate setup, custom ports, and troubleshooting.

## Proton Studio

Proton Studio is a desktop app for designing Atom data models, writing Cedar
access policies, running tests, and launching your app locally.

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

After installing the [Linux dependencies](#linux-dependencies), paste this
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

## Development

Build the Docker images with an incremental development backend:

```bash
make build-dev
make up
```

This reuses the Rust build cache between builds and uses the existing cached UI
build. The first build still compiles dependencies. `make build` continues to
build the release backend.

Measured `make build-dev` wall-clock times on 2026-09-26, including both the
backend and UI image builds, with Docker 28.5.2 and 16 CPUs / approximately
31 GiB of memory available to Docker:

| Scenario | Total time |
| --- | ---: |
| First measured run, existing cache, no source changes | 5.47 seconds |
| Immediate repeat, no source changes | 3.17 seconds |

Both runs succeeded and reused the cached Rust and UI compilation layers;
neither performed compilation. These are unchanged-build timings, not cold-build
or source-change rebuild timings, and do not establish a speedup over
`make build`. Cold builds and rebuilds after source changes have not been
measured in this benchmark. Results depend on the machine and available cache.

Host builds link with [mold](https://github.com/rui314/mold) for faster
rebuilds (configured in `.cargo/config.toml`), so first install it:

```bash
sudo apt install clang mold
```

Start only PostgreSQL and run Atom on the host:

```bash
make db
cargo run
```

For a single-process SQLite deployment, keep your normal authentication and
encryption settings in `.env`, then select a local database file:

```bash
test -f .env || cp .env.example .env
mkdir -p data
DATABASE_URL="sqlite://data/atom.db" cargo run --locked
```

Atom creates the file and applies the SQLite migrations automatically. The
example `.env` contains development credentials and an encryption key. For a real
deployment, replace `ADMIN_SECRET` and generate a unique `ATOM_KEY_ENCRYPTION_KEY`
with `openssl rand -base64 32`; store that key securely and retain it across
restarts. Atom generates its ES256 signing keys automatically. Switching
`DATABASE_URL` does not transfer existing data between backends. See the
[SQLite operations guide](docs/content/docs/operations/sqlite.mdx) for backups
and the single-process storage requirement.

Run the standard checks:

```bash
cargo fmt --all --check
cargo clippy --locked -- -D warnings
cargo test --locked
```

Database-backed integration tests require `DATABASE_URL`:

```bash
cargo test --locked -- --include-ignored
```

Build and test the UI:

```bash
cd ui
pnpm install --frozen-lockfile
pnpm lint
pnpm test
pnpm build
```

Build the documentation website:

```bash
cd docs
pnpm install --frozen-lockfile
pnpm build
```

## API contracts

The files below are the contract, and tests hold the running service to them.
v2 may change them wherever that makes the design better; it does not keep v1
clients working.

Schema changes are forward migrations, one per database. The baseline they
start from, `001_initial.sql`, keeps the checksum in
`scripts/migrations-baseline.sha384`.

```bash
make proto
make proto-lint
make proto-check
bash scripts/check-migrations.sh
```

The canonical artifacts are:

- [`apidocs/openapi.yaml`](apidocs/openapi.yaml)
- [`apidocs/graphql-schema.graphql`](apidocs/graphql-schema.graphql)
- [`proto/atom/v1/atom.proto`](proto/atom/v1/atom.proto)

## Repository layout

| Path | Purpose |
| --- | --- |
| `src/` | Rust service implementation |
| `ui/` | Optional Atom administration UI |
| `docs/` | Documentation website and archived design history |
| `api/` and `apidocs/` | Versioned and generated API contract artifacts |
| `config/` | Demo and example bootstrap/callout configuration |
| `examples/` | Runnable integrations, demos, and API collections |
| `migrations/` | Immutable PostgreSQL migrations |
| `migrations/sqlite/` | SQLite migrations for the same domain schema |
| `proto/` | Atom-owned and vendored protobuf contracts |
| `scripts/` | Validation and maintenance scripts |
| `tests/` | Database-backed integration and contract tests |

## Security

Atom defaults to online authorization: identity tokens contain no permissions,
and policy changes take effect without waiting for token expiry. Production
deployments must use strong encryption keys, secure PostgreSQL, TLS or a trusted
service mesh, and network restrictions around administrative and metrics
endpoints. See the [documentation](https://www.absmach.eu/docs/atom/) for the
full deployment and security requirements.
