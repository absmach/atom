# Atom UI

The optional administration interface for Atom. It is a Next.js application
that uses Atom's GraphQL API for identity, authorization, audit, and PKI
management.

## Development

Start Atom first, then run:

```bash
pnpm install --frozen-lockfile
ATOM_GRAPHQL_URL=http://localhost:8080/graphql pnpm dev
```

On a development server, `ATOM_UI_DEV_PASSWORD` fills in the sign-in form for
the person named in `/login?as=`, with that password. `proton run` uses it for
its development database. Production builds ignore it.

Open <http://localhost:3000>.

## Validation

From the root of the repository:

```bash
pnpm lint
pnpm typecheck
pnpm test
pnpm build
```

Its components and styles are in [`packages/`](../packages), shared with Proton
Studio. The production container is built from [`Dockerfile`](Dockerfile), with
the repository as its context. The root
Compose stack starts the published UI profile with `make up`.
