<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->

# Package manager

Always use `pnpm` for all package management tasks in this project — installing, adding, removing, and running scripts. Never use `npm` or `yarn`.

## Atom v2 console

Follow the root [AGENTS.md](../AGENTS.md) for app and authorization contracts.
This console operates on the running Atom app. Proton Studio in
`proton/apps/gpui` is the separate authoring and SQL exploration tool.

- Build data views from model metadata in `lib/app-data.ts`. Respect model
  scope, typed fields, references and hidden values. Keep business-specific
  labels, role assumptions and fixed tenant model names out of generic views.
- Use the shell's `useTenant` and `tenantQueryValue` from `lib/tenant/context.ts`
  to pass the current selection to scoped calls. Global means no selection.
  Never send the UI sentinel as an ID or treat it as access to every tenant.
  In multi-tenant apps keep ordinary actions within the active tenant.
- Treat agents as individual principals in identity, credential, role and
  grant screens. Show each agent's own permissions and audit identity.
  Never infer privileges from the agent kind or MCP access.
- Keep authorization, filtering and pagination on the server. Avoid
  per-row requests and full dataset downloads for lists and CRUD views.
- Key scoped results by tenant and caller or invalidate them on context
  changes. Reset cursors, selections and edit dialogs when their scope changes.
  Test switching tenants while a previous request is still in flight.
- Use server-authorized rows, fields and totals. Preserve the server's sort
  and cursor semantics.
  Keep access denied, missing tenant, empty result and request failure distinct.
- Components and styles shared with Proton Studio are in `packages/`. They do
  not import Next.js or anything of the console: navigation comes from
  `@atom/ui/navigation`, data from what the console hands them.
- Add focused tests for features and edge cases. From the root of the
  repository, run `pnpm test`, `pnpm typecheck` and `pnpm lint`. For changes
  to tenant or record interactions, verify the rendered flow with scoped and
  global callers, including switching back to a previously selected tenant.
  Make end-to-end flows and performance checks routine after major changes.
  Use focused checks during small iterations.
