# `@absmach/atom-sdk`

Zero-dependency TypeScript runtime client for Atom Identity & Authorization (Node >= 20 and modern browsers using native `fetch`).

## Features

- **Auth & Sessions (`client.auth`)**: public auth config, signup, password/shared-key login (GraphQL bearer and REST cookie modes), OAuth handoff (`createOAuthStartUrl`, `exchangeOAuthCode`, `inspectOAuthVerification`), single-flight rotating refresh tokens, logout, session introspection, and workspace/tenant switching.
- **Typed Collections (`client.collection<T>(kind)` / `client.resources`)**: CRUD (`list`, `get`, `create`, `update`, `delete`, `batch`), client-side `ResourceAttributeQuery` validation (`attributesIn`, `orderAttribute`, `orderAttributeType`), and `MaybeUndefined` `alias` semantics (`null` clears, `undefined` omits).
- **Atomic Batch & Leases (`client.batch`)**: `commitObjectChanges` with automatic `requestId` idempotency and `expectedRevision` checks, plus `acquireLease`, `renewLease`, `releaseLease`, and `validateLease`.
- **Files (`client.files`)**: raw upload/replace, delete, GraphQL metadata lookup, `Range` / `If-None-Match` / signed-URL downloads, and signed URL issuance.
- **Contract-faithful Errors (`AtomError`)**: decodes all 9 frozen `AppError::public_contract()` codes, the 6 `object_changes` override codes, `retryable`, `retryAfterSeconds`, `requestId`, and GraphQL `partialData`.

## Usage

```ts
import { AtomClient, MemoryTokenStore } from "@absmach/atom-sdk";

const atom = new AtomClient({
  baseUrl: "https://auth.example.com",
  tokenStore: new MemoryTokenStore(),
});

await atom.auth.login({
  identifier: "user@example.com",
  secret: "correct-horse-battery-staple",
});

const invoices = atom.collection<{ status: string; amount: number }>("invoice");
const page = await invoices.list({
  attributesIn: { status: ["open", "overdue"] },
  orderAttribute: "amount",
  orderAttributeType: "NUMBER",
  dir: "desc",
});
```

## Development

```bash
pnpm --dir sdk/ts install --frozen-lockfile
pnpm --dir sdk/ts lint
pnpm --dir sdk/ts typecheck
pnpm --dir sdk/ts build
pnpm --dir sdk/ts test
```
