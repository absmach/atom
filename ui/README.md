# Atom's console

The web console that administers a running Atom: tenants, entities, audit,
certificates, the app's data and the database. It is a static app (React,
Vite) that Atom serves itself under `/console/` when `ATOM_UI_DIR` names its
built files, as Atom's image does. It uses Atom's own API with Atom's own
session cookie.

## Development

Start Atom first, then run in this folder:

```bash
pnpm install --frozen-lockfile
ATOM_URL=http://127.0.0.1:8080 pnpm dev
```

Open <http://127.0.0.1:3000/console/>. The development server passes every
other address on to the Atom at `ATOM_URL`.

`proton run` prints the address of a console on a development database. It
serves what `pnpm build` last made of this folder.

## Validation

From the root of the repository:

```bash
pnpm lint
pnpm typecheck
pnpm test
pnpm build
```

End-to-end tests, in a browser and against the console of a running Atom:

```bash
cd ui
ATOM_CONSOLE_URL=http://127.0.0.1:8080/console ATOM_ADMIN_SECRET=... pnpm e2e
# With ATOM_SMTP_PORT, the tests take the emails of an Atom that was started with
# that port, ATOM_SMTP_HOST=127.0.0.1 and ATOM_SMTP_TLS=none.
```

Without `ATOM_ADMIN_SECRET` they use the password of a `proton run`.

Its components and styles are in [`packages/`](../packages), shared with Proton
Studio.
