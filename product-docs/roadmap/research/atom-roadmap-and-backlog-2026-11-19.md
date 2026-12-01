# Atom roadmap and implementation backlog

Date: 19 November 2026. Repository: `absmach/atom`. Delivery team: one engineer assisted by AI.

This is a proposed backlog, with 1 initiative, 21 epics and 94 draft stories. The ten immediate stories have task checklists and conditional effort ranges. Later stories describe outcomes and acceptance criteria, but need current-source refinement and splitting before implementation. No GitHub issues have been created or changed.

Read the [companion research and source audit](universal-backend-plan-2026-11-19.md) for current capability evidence, competitor references and architecture decisions. The [structured backlog](atom-roadmap-and-backlog-2026-11-19.json) contains the same planning records. Local `ATOM-*` IDs are planning handles, not GitHub issue numbers.

The [AWS Lambda and Fly Machines deployment plan](atom-serverless-deployment-plan-2026-11-19.md) expands ATOM-E06-S04 with portable runtime roles, persistence profiles, provider limits and an ordered qualification plan.

## 1. Use this simple hierarchy

```text
Initiative: complete managed backend for AI-generated frontends
  Epic: authorized realtime
    Story: stop protected updates after access is revoked
      Tasks: define the revocation bound; implement invalidation; verify replay/delivery
```

The initiative is the overall product outcome. An epic groups a capability that takes multiple stories. A story delivers one observable outcome; its tasks are implementation checkboxes. Define epics before breaking them into stories, then work on one ready story at a time. This is a chosen lightweight convention based on [initiatives, epics and stories](https://www.atlassian.com/agile/project-management/epics-stories-themes/), with tasks kept inside stories.

## 2. Overall initiative

**ATOM-I01: The complete managed backend for AI-generated frontend applications.** An AI platform declares and manages an application's backend through Atom; generated web, mobile and desktop frontends use Atom runtime APIs. Atom provides the backend execution without a separately generated backend server per app.

Coverage includes CRM/business apps, headless CMS/content sites, ecommerce, IoT/IIoT, supervisory SCADA, cloud resource control and future domains through versioned modules/providers. The AI builder still supplies a backend definition: data, permissions, identity options, actions and integrations. Atom executes it. Routine application requests call runtime APIs directly; they do not require an LLM.

Atomic is the first recommended integration because its full generation and runtime lifecycle can be controlled and tested. Other builders require their own qualified management and runtime integrations. This delivery order preserves the broad product scope.

## 3. First work: the ordered immediate queue

These are selected stories from foundation epics, not completion of those entire epics. Fix confirmed prerequisites encountered on the selected path before proceeding. A qualification story verifies existing behavior; it does not quietly include implementing a missing subsystem.

| Order | Story | Outcome | Conditional effort |
| --- | --- | --- | --- |
| 1 | ATOM-E01-S01 | Refresh the capability baseline and existing issues | 0.5 day triage; implementation fixes are separate stories |
| 2 | ATOM-E01-S02 | Define AppSpec v0 for one supported application shape | 0.5–1 day for a bounded contract, if existing primitives are adequate |
| 3 | ATOM-E02-S01 | Qualify one app's identity boundary | 0.5–1 day qualification only; full #99 implementation excluded |
| 4 | ATOM-E04-S01 | Qualify a launch permission matrix | 0.5–1 day qualification; defect repair estimated separately |
| 5 | ATOM-E01-S03 | Preview an app-backend change without executing it | 0.5–1 day for one existing operation path |
| 6 | ATOM-E01-S04 | Apply one backend plan idempotently | About 1 day only if the underlying provisioning path already exists |
| 7 | ATOM-E05-S01 | Connect a generated frontend to real Atom auth and data | About 1 day for an existing API/client path; otherwise split |
| 8 | ATOM-E05-S02 | Regenerate and publish a compatible change without data loss | 0.5–1 day for a frontend-compatible change |
| 9 | ATOM-E06-S01 | Restore one app stack in isolation | About 1 day for a small selected stack; otherwise split |
| 10 | ATOM-E06-S02 | Rehearse the complete paid-launch workflow | 0.5–1 day rehearsal plus defect contingency |

Launch gates that may change this queue:

- An exposed identity/data boundary must work even if an associated issue is scheduled for broader work later.
- Reconcile #99, #110, #112, #121, #122, #123, #131 and #130 where the launch touches their paths. Open tracker status is not proof of a current defect; fix confirmed blockers before release.
- Pull ATOM-E09-S01 into the immediate queue if files are exposed.
- Do not offer unsupported schema evolution, enterprise SSO, realtime, commerce invariants or other domain guarantees merely because a UI can be generated.
- Operations and authorization are cross-cutting gates for each new capability, not one-time completion at the end.
- Before a paid launch, require ongoing off-machine backup/retention/failure alerts, named incident/support ownership, clear supported scope and data lifecycle information, agreed terms and a working payment/invoice process. A new automated billing subsystem is not a prerequisite.

**First concrete task:** ATOM-E01-S01. Refresh current source/deployment evidence and reconcile existing work before opening duplicate feature issues. Then define AppSpec v0 and its acceptance examples.

## 4. Capability order

Dependencies describe required contracts for selected work, not a requirement to finish every story in every parent epic. Auth, authorization and operations remain release gates throughout. A commerce or IoT customer can pull forward a qualified provider path without waiting for unrelated search or SSO work.

| Wave | Epic | Capability | Default timing |
| --- | --- | --- | --- |
| Foundation | ATOM-E01 | AI control plane, AppSpec and app lifecycle | Selected stories now; remaining work next |
| Foundation | ATOM-E02 | Authentication and tenant-local identity | Selected stories now; remaining work next |
| Foundation | ATOM-E03 | Application data, queries and migrations | Selected stories now; remaining work next |
| Foundation | ATOM-E04 | Authorization on every backend path | Selected stories now; remaining work next |
| Foundation | ATOM-E05 | Generated frontend runtime and AI-builder integrations | Selected stories now; remaining work next |
| Foundation | ATOM-E06 | Production operations, recovery and customer administration | Selected stories now; remaining work next |
| Delivery | ATOM-E07 | Committed events, replay and transport contracts | Next, once required contracts exist |
| Delivery | ATOM-E08 | Authorized realtime and synchronization | Next, once required contracts exist |
| Delivery | ATOM-E09 | Files, resumable upload, media and CDN | Next, once required contracts exist |
| Delivery | ATOM-E10 | Durable jobs and schedules | Next, once required contracts exist |
| Delivery | ATOM-E21 | Headless CMS and content publishing | Next after shared data/permission contracts; extensions follow their own prerequisites |
| Execution | ATOM-E11 | Managed actions, business rules and isolated functions | Next, once required contracts exist |
| Execution | ATOM-E12 | Workflows, webhooks and integrations | Next, once required contracts exist |
| Execution | ATOM-E13 | Durable notifications and mobile/desktop delivery | Next, once required contracts exist |
| Execution | ATOM-E14 | Full-text search, vectors and governed AI | Next, once required contracts exist |
| Expansion | ATOM-E15 | Enterprise identity federation and directory | Later; pull forward for a named customer |
| Expansion | ATOM-E16 | Atom as an identity provider and opt-in multi-app SSO | Later; pull forward for a named customer |
| Expansion | ATOM-E17 | Commerce module and providers | Later; pull forward for a named customer |
| Expansion | ATOM-E18 | Devices, telemetry and IoT/IIoT | Later; pull forward for a named customer |
| Expansion | ATOM-E19 | Supervisory SCADA, alarms and edge | Later; pull forward for a named customer |
| Expansion | ATOM-E20 | Cloud resource providers and reconciled control plane | Later; pull forward for a named customer |

Recommended dependency order: shared app/auth/data contracts → durable events and jobs → authorized live delivery, notifications and indexing → managed actions/workflows → broader qualified domain providers. Files can advance independently once their authority/recovery contracts exist. MFA or enterprise federation moves earlier when required by the selected customer.

CMS core follows app/schema/permission contracts. Media follows the selected E09 file contracts; scheduled publication needs a one-off scheduling extension to E10; content events/webhooks use E07/E12. Basic CMS can advance before full CDN, realtime or workflow delivery. E21 is a stable planning ID, not a requirement to implement it after E20.

## 5. Authentication, realtime authorization and SSO are different work

| Capability | Meaning | Epic |
| --- | --- | --- |
| Authentication | Signup/login, account verification/recovery, sessions and credential lifecycle | E02 |
| MFA and passkeys | Extra-factor assurance and passwordless credentials, including recovery | E02 |
| Realtime authorization | Which live/replayed updates a currently authorized user may receive, and what happens on revocation | E04, E07, E08 |
| Inbound enterprise SSO | An Atom-backed app accepts an organization's OIDC/SAML identity provider | E15 |
| Atom as an identity provider | Atom provides a qualified OIDC issuer for registered client applications | E16 |
| Opt-in multi-app SSO | Explicit shared-login trust between chosen apps; independent app identities remain the default | E16 and existing #99 |

Existing Google/GitHub/OIDC login does not establish a complete enterprise federation or OIDC-provider product. Protect the tenant-local identity direction in [#99](https://github.com/absmach/atom/issues/99); never merge unrelated app accounts merely because email matches.

## 6. Workflow for one engineer plus AI

`Backlog → Ready → In progress → Verify → Done`

1. Select one weekly customer outcome and order the required stories.
2. Move a story to Ready only when its scope, acceptance checks, dependencies and current implementation are clear. Split work larger than approximately two days.
3. Keep one active story. Use AI for scoped implementation and checks; review changes and negative cases before merging.
4. Use small PRs linked to the story. Track confirmed defects separately from feature work and short research spikes.
5. In Verify, attach acceptance evidence and run relevant repository checks. For affected runtime behavior, include the real integration/recovery path.
6. Mark Done only when the declared scope passes. Record source-complete, deployed and qualified separately; do not present a merged PR as a live production feature.

Use a blocked flag containing the blocker, owner and next action. Use P0 for a real selected-release blocker; P1 for the next capability; P2 for later work. One active story is a recommendation for this solo workflow, informed by [Kanban WIP limits](https://www.atlassian.com/agile/kanban/wip-limits/), not a universal rule.

### Ready checklist

- [ ] A named actor, outcome and explicit exclusions
- [ ] Measurable acceptance criteria and known dependencies
- [ ] Existing issue and current implementation checked
- [ ] Approximately half a day to two days; split larger work before Ready

### Done checklist

- [ ] Acceptance evidence and relevant positive and negative checks
- [ ] API/schema compatibility and documentation updated where affected
- [ ] No credentials in browser bundles, logs or Git
- [ ] Deployment and isolated recovery evidence when affected
- [ ] Record source-complete, deployed and qualified separately

## 7. First-week target and limits

**Target:** One qualified Atomic-to-Atom prompt-to-published-app path on existing adequate primitives.

Conditional target only. The ten immediate items are an ordered queue, not a promise that all fit this week. If a major prerequisite is absent, fix/refine it and replan the launch.

| Window | Focus |
| --- | --- |
| Day 1 | Pin baseline, triage existing issues, bound AppSpec and launch contract. |
| Day 2 | Qualify selected identity/permission paths and strict dry-run. |
| Days 3–4 | One existing provisioning path, real frontend persistence and compatible regeneration. |
| Day 5 | Isolated recovery, ongoing backups, operating limits and customer/support handoff for that path. |
| Days 6–7 | End-to-end rehearsal, repair and contingency; avoid promising another major subsystem. |

Full realtime, arbitrary functions, enterprise SSO, CMS, commerce, IoT/SCADA and cloud provisioning are separate delivery streams. A production claim covers only the implemented and qualified paths. No reliable date for the whole universal platform is assigned before baseline triage, provider choices and actual delivery throughput.

## 8. Epic and story drafts

Starting points below summarize the companion audit at the recorded revisions; they are not a fresh runtime certification. Refresh them before implementation. Future compound drafts explicitly require splitting. Their acceptance criteria are a refinement starting point, not a substitute for protocol or domain design.

### ATOM-E01 — AI control plane, AppSpec and app lifecycle

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** A builder can describe, provision and safely update an app backend without manual per-app backend programming.

**Starting point:** Current remote main has MCP and API contracts. A complete versioned app-backend plan/apply lifecycle is not established.

**Prerequisite contracts:** None; establishes the shared foundation.

#### ATOM-E01-S01 — Refresh the capability baseline and existing issues

**Actor:** AI app-building platform. **Outcome:** Plan against current implementation rather than stale assumptions.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

Acceptance criteria:

- [ ] Record source revision, deployed versions and implemented/deployed/qualified status for the selected launch path.
- [ ] Triage existing issues against current code and PRs; identify actual release blockers and unsupported capabilities.

Task checklist:

- [ ] Pin the intended source and deployed release versions.
- [ ] Classify each selected capability as implemented, deployed and qualified.
- [ ] Reconcile the existing issue/PR and select concrete release acceptance flows.

**Size/refinement:** 0.5 day triage; implementation fixes are separate stories.

#### ATOM-E01-S02 — Define AppSpec v0 for one supported application shape

**Actor:** AI app-building platform. **Outcome:** Describe the supported backend as machine-readable configuration.

**Type/priority/timing:** story; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S01.

Acceptance criteria:

- [ ] Define app, tenant, environment, schema, policies, auth options, capability versions and secret references; reject unsupported fields.
- [ ] Management authority is scoped to the project/environment and cannot be placed in generated browser code.

Task checklist:

- [ ] Write one representative AppSpec and reject unsupported options.
- [ ] Define project, tenant and preview/production authority.
- [ ] Version the contract and document private secret references.

**Size/refinement:** 0.5–1 day for a bounded contract, if existing primitives are adequate.

#### ATOM-E01-S03 — Preview an app-backend change without executing it

**Actor:** AI app-building platform. **Outcome:** Review a precise plan before changing state.

**Type/priority/timing:** story; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S02.

Acceptance criteria:

- [ ] Dry-run validates authority and inputs and reports additions, updates, removals and unsupported operations.
- [ ] Repeated dry-runs produce no database, identity, file or provider side effects.

Task checklist:

- [ ] Validate schema and delegated authority without writes.
- [ ] Report supported changes and conflicts in a machine-readable plan.
- [ ] Verify that dry-run leaves both local and provider state unchanged.

**Size/refinement:** 0.5–1 day for one existing operation path.

#### ATOM-E01-S04 — Apply one backend plan idempotently

**Actor:** AI app-building platform. **Outcome:** Retry provisioning after a lost response without duplicates.

**Type/priority/timing:** story; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S03.

Acceptance criteria:

- [ ] One existing provisioning path creates the declared backend and records its version; replaying the same operation is safe.
- [ ] Changed input, stale version or partial failure returns a diagnosable conflict/recovery state rather than silent success.

Task checklist:

- [ ] Bind the plan to app/environment/version and an operation identity.
- [ ] Use current tenant/schema/policy primitives for one supported shape.
- [ ] Exercise lost-response retry and partial failure recovery.

**Size/refinement:** About 1 day only if the underlying provisioning path already exists.

#### ATOM-E01-S05 — Manage app secrets and lifecycle transitions

**Actor:** AI app-building platform. **Outcome:** Keep configuration current through promotion, suspension, rotation and deletion.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Existing work:** [#122](https://github.com/absmach/atom/issues/122). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Secret references are private, app-scoped and versioned; rotation has an explicit retirement policy.
- [ ] Promotion, suspend and delete have documented data-retention and recovery behavior; split each transition before Ready.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E02 — Authentication and tenant-local identity

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** Each app gets a predictable account, login, recovery and session lifecycle.

**Starting point:** Password, OAuth/OIDC, key/certificate and session primitives exist. Tenant-local identity, refresh and invitation trackers require current-source reconciliation.

**Prerequisite contracts:** ATOM-E01

#### ATOM-E02-S01 — Qualify one app's identity boundary

**Actor:** app user or app operator. **Outcome:** Keep accounts and recovery isolated between independent apps.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S02.

**Existing work:** [#99](https://github.com/absmach/atom/issues/99). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Using the same email in two app tenants does not implicitly share account, credential, session, role or recovery authority.
- [ ] Record the existing #99 implementation state and selected launch behavior; this qualification does not implement all of #99.

Task checklist:

- [ ] Inspect #99 and its integration branch/current main.
- [ ] Exercise two app tenants with the same email.
- [ ] Record signup/login/recovery/session ownership and open small fixes for failures.

**Size/refinement:** 0.5–1 day qualification only; full #99 implementation excluded.

#### ATOM-E02-S02 — Make account email, signup, verification and invitations coherent

**Actor:** app user or app operator. **Outcome:** Complete supported account flows without contradictory identity state.

**Type/priority/timing:** story; P0; Launch gate if affected. **State:** draft backlog.

**Existing work:** [#110](https://github.com/absmach/atom/issues/110), [#121](https://github.com/absmach/atom/issues/121). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] The selected flow uses canonical verified email consistently across password and supported OAuth paths.
- [ ] Signup/login/linking/resend/expiry rules are explicit, tested and do not silently reset terminal invitations; split into small stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E02-S03 — Qualify session refresh, logout and credential retirement

**Actor:** app user or app operator. **Outcome:** Stop using expired, revoked or retired credentials.

**Type/priority/timing:** story; P0; Launch gate if affected. **State:** draft backlog.

**Existing work:** [#100](https://github.com/absmach/atom/issues/100), [#122](https://github.com/absmach/atom/issues/122). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Qualify access expiry, rotating refresh behavior and logout/revocation against current implementation.
- [ ] Service-token replacement follows an explicit retirement policy; open #100/#122 are triaged rather than assumed absent.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E02-S04 — Add MFA with enrollment and recovery

**Actor:** app user or app operator. **Outcome:** Require an extra factor on selected sensitive flows.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Select one factor and define enrollment, challenge, recovery, reset and session assurance before implementation.
- [ ] Positive and negative tests cover lockout, replay and bypass across all enabled transports; split design/enrollment/challenge/recovery.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E02-S05 — Add passkeys for a supported client

**Actor:** app user or app operator. **Outcome:** Authenticate without a password while retaining safe account recovery.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

Acceptance criteria:

- [ ] Define relying-party/origin binding, enrollment and authentication for one web client.
- [ ] Credential removal and recovery cannot bypass the account's required assurance; split enrollment/login/recovery.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E03 — Application data, queries and migrations

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** Generated apps have durable, validated data with predictable query and change behavior.

**Starting point:** JSON resources, PostgreSQL/SQLite adapters and bounded conditional batches/revisions exist. Typed resource validation, rich queries and migration scope need extension.

**Prerequisite contracts:** ATOM-E01

#### ATOM-E03-S01 — Enforce a resource schema on every write path

**Actor:** AI platform and app user. **Outcome:** Keep invalid generated or client data out of storage.

**Type/priority/timing:** story; P0; Launch gate where schema is advertised. **State:** draft backlog.

**Existing work:** [#112](https://github.com/absmach/atom/issues/112). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Resource/profile applicability and attribute validation use a shared contract.
- [ ] Single writes, batches and all enabled transports obey the same rules; reconcile existing #112 first.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E03-S02 — Define indexed queries, references and uniqueness

**Actor:** AI platform and app user. **Outcome:** Query and relate application records predictably.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Specify supported filters, sort order, deterministic pagination, indexes and one reference/uniqueness rule.
- [ ] State PostgreSQL/SQLite differences and reject unsupported operations; split query/index/constraint stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E03-S03 — Qualify existing transactions and safe retries

**Actor:** AI platform and app user. **Outcome:** Preserve business data through conflicts and repeated requests.

**Type/priority/timing:** story; P0; Launch gate if used. **State:** draft backlog.

**Existing work:** [#123](https://github.com/absmach/atom/issues/123). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Qualify conditional batches, revisions, idempotency and lease/fencing behavior against current contracts.
- [ ] Document operation/retention limits and triage #123; a bounded local batch is not an atomic external-provider transaction.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E03-S04 — Migrate and export app data safely

**Actor:** AI platform and app user. **Outcome:** Evolve an app without losing or crossing tenant data.

**Type/priority/timing:** story; P0; Launch gate for incompatible updates. **State:** draft backlog.

**Existing work:** [#131](https://github.com/absmach/atom/issues/131). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Use a tenant-scoped, versioned, checksummed migration with dry-run/idempotency; reconcile #131 and transformations beyond the current batch cap.
- [ ] Qualify export/restore and compatibility for each supported adapter; split migration design, execution and import/export.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E04 — Authorization on every backend path

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** Every supported feature enforces the app's current authority consistently.

**Starting point:** RBAC/ABAC, deny precedence and token ceilings are strengths. Create/list/query/field and future stream semantics need explicit contracts.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03

#### ATOM-E04-S01 — Qualify a launch permission matrix

**Actor:** app owner. **Outcome:** Prevent cross-app and unauthorized access through the exposed API.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E02-S01.

Acceptance criteria:

- [ ] Test owner/member/stranger, another tenant, scoped tokens and explicit deny across selected direct, list, write and batch paths.
- [ ] Disabled principals, frozen tenants and revoked authority fail as declared; attach negative evidence and resolve failures before release.

Task checklist:

- [ ] List every exposed launch read/write path.
- [ ] Run allow/deny, cross-tenant and token-ceiling cases.
- [ ] Exercise disable/freeze/revocation and record evidence.

**Size/refinement:** 0.5–1 day qualification; defect repair estimated separately.

#### ATOM-E04-S02 — Define collection-scoped create and conditional-list behavior

**Actor:** app owner. **Outcome:** Make app policies usable for normal data operations.

**Type/priority/timing:** story; P0; Launch gate where needed. **State:** draft backlog.

Acceptance criteria:

- [ ] Choose a scoped create rule for one resource kind rather than a broad tenant-wide grant.
- [ ] Specify conditional list/filter/count/pagination semantics before implementation; split the design spike and each supported reader.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E04-S03 — Add protected fields and safe projections

**Actor:** app owner. **Outcome:** Avoid exposing or changing protected attributes through broad records.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Define read projections and protected writes for one schema.
- [ ] Direct/list/batch/derived paths apply the same field rules and do not leak protected values through counts or errors.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E04-S04 — Keep delegated and background authority current

**Actor:** app owner. **Outcome:** Stop stale authority from persisting in derived execution.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Define which principal, tenant, token ceiling and purpose each delegated job/action uses.
- [ ] Permission changes, account disablement and tenant freeze invalidate cached or delegated access according to a measured contract.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E05 — Generated frontend runtime and AI-builder integrations

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** An AI platform produces a working frontend backed by real Atom services.

**Starting point:** GraphQL/gRPC/REST, contracts and MCP provide a starting point. Build-time tools and application runtime connectivity are separate.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04

#### ATOM-E05-S01 — Connect a generated frontend to real Atom auth and data

**Actor:** AI app-building platform. **Outcome:** Build an app whose changes persist without a generated backend server.

**Type/priority/timing:** story; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S04, ATOM-E04-S01.

Acceptance criteria:

- [ ] A selected Atomic generation prompt provisions the backend and wires runtime login, query and mutation through supported APIs.
- [ ] New records and edits survive full refresh and service restart; preview credentials cannot write production.

Task checklist:

- [ ] Wire a selected Atomic generation prompt to Atom runtime auth/data.
- [ ] Remove mock-only persistence from this qualified flow.
- [ ] Verify full refresh, service restart and preview/production separation.

**Size/refinement:** About 1 day for an existing API/client path; otherwise split.

#### ATOM-E05-S02 — Regenerate and publish a compatible change without data loss

**Actor:** AI app-building platform. **Outcome:** Improve a generated app while preserving its real users' data.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E05-S01.

Acceptance criteria:

- [ ] A frontend-compatible regeneration and promotion preserve existing records and identity boundaries.
- [ ] Incompatible schema changes are blocked until a supported migration exists; failure leaves a known recoverable deployment state.

Task checklist:

- [ ] Create real records before regeneration.
- [ ] Promote one compatible frontend change and verify old records.
- [ ] Demonstrate rejection of unsupported data migration and recovery after failure.

**Size/refinement:** 0.5–1 day for a frontend-compatible change.

#### ATOM-E05-S03 — Provide runtime bindings and repair diagnostics

**Actor:** AI app-building platform. **Outcome:** Let agents connect and repair applications reliably.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Generate a small typed runtime client/template for the supported APIs; ordinary app traffic needs no per-request LLM.
- [ ] Return machine-readable capability, validation and operation errors without credentials or sensitive data; split client/contracts/diagnostics.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E05-S04 — Qualify another builder and client target

**Actor:** AI app-building platform. **Outcome:** Expand beyond Atomic using demonstrated integration paths.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

Acceptance criteria:

- [ ] Separate management/MCP integration from runtime API integration and qualify one external builder through its supported mechanism.
- [ ] Qualify a mobile/desktop client target separately; do not claim a native Lovable/Base44 partnership or backend replacement.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E05-S05 — Provide a small product CLI and app administration surface

**Actor:** AI platform operator. **Outcome:** Inspect and operate app backends through a supported repeatable interface.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S04.

**Existing work:** [#81](https://github.com/absmach/atom/issues/81). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Expose capability inspection, app/environment selection and the existing plan/apply/status operations through a small CLI or equivalent product client.
- [ ] Add minimal app-admin diagnostics and credential-safe outputs; split each operator operation and avoid a competing implementation of management rules.

**Size/refinement:** Unestimated draft; start with one operation and client target.

#### ATOM-E05-S06 — Qualify MCP transport, authentication and project selection

**Actor:** AI app-building platform. **Outcome:** Use Atom management tools through the target client without losing authority boundaries.

**Type/priority/timing:** qualification; P1; Next; required before exposing a new target integration. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S03, ATOM-E04-S01.

Acceptance criteria:

- [ ] Test the actual supported transport/authentication/client combination and define which project, tenant, environment and operation identity each tool call selects.
- [ ] Reject wrong-project, missing-authority and unsafe dry-run calls; document capabilities rather than assuming existing MCP supports every transport or OAuth feature.

**Size/refinement:** Estimate after selecting the target MCP client and auth/transport profile.

### ATOM-E06 — Production operations, recovery and customer administration

**Wave/timing:** Foundation. Now — selected release stories; the whole epic is not a one-week commitment.

**Outcome:** Operate the supported product reliably for paying customers.

**Starting point:** Packaging, health, migrations and metrics exist. Complete recovery, managed operations and scale-to-zero are not established guarantees.

**Prerequisite contracts:** ATOM-E01

#### ATOM-E06-S01 — Restore one app stack in isolation

**Actor:** Atom operator. **Outcome:** Recover real backend data and its matching authority/configuration.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E05-S01.

Acceptance criteria:

- [ ] Restore database, files where used, keys, secret references/configuration and compatible version into an isolated target.
- [ ] Verify login, reads/writes and selected invariants without touching production; record measured recovery time and data loss window.
- [ ] For the supported launch, configure ongoing off-machine backups with retention and failed-backup alerts; verify that restore material is accessible independently of the running host.

Task checklist:

- [ ] Inventory DB, blobs, keys, private configuration and matching versions.
- [ ] Restore a private isolated copy.
- [ ] Verify access and data invariants and record recovery measurements.
- [ ] Check the ongoing backup schedule, retention, off-machine copy and failure notification path.

**Size/refinement:** About 1 day for a small selected stack; otherwise split.

#### ATOM-E06-S02 — Rehearse the complete paid-launch workflow

**Actor:** Atom operator. **Outcome:** Release only the capabilities that work end to end.

**Type/priority/timing:** qualification; P0; Immediate. **State:** draft backlog.

**Story prerequisites:** ATOM-E05-S02, ATOM-E06-S01.

Acceptance criteria:

- [ ] Run generation, auth, permissions, persistence, compatible update, publish and recovery on the selected release.
- [ ] Record rollout/rollback procedure, redacted diagnostics, operating limits and unresolved qualification gaps; fix release blockers first.
- [ ] Name the incident/support owner and publish the supported pilot scope, data-handling/retention/export/deletion information and agreed customer terms; establish an invoice/payment process, which may be manual.

Task checklist:

- [ ] Execute the full selected customer workflow against the release.
- [ ] Check operating limits, redacted diagnostics and rollback compatibility.
- [ ] Record passed, failed and unqualified behavior; repair actual blockers.
- [ ] Confirm support ownership and the minimal paid-pilot customer/commercial handoff.

**Size/refinement:** 0.5–1 day rehearsal plus defect contingency.

#### ATOM-E06-S03 — Set limits, observability and incident tools

**Actor:** Atom operator. **Outcome:** Contain app load and diagnose failures without exposing secrets.

**Type/priority/timing:** story; P0; Minimum release limits; expand next. **State:** draft backlog.

Acceptance criteria:

- [ ] Choose per-app request/storage/execution budgets and demonstrate one overload/failure path.
- [ ] Expose useful operation history, metrics and redacted errors with an operator incident/recovery procedure; split each surface.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E06-S04 — Add managed metering, billing and deployment modes

**Actor:** Atom operator. **Outcome:** Operate hosted service plans and additional qualified topologies.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Existing work:** [#42](https://github.com/absmach/atom/issues/42), [#120](https://github.com/absmach/atom/issues/120). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Meter attributable usage and define plan enforcement; Atomic's Stripe setup is not proof of Atom Cloud billing.
- [ ] Qualify upgrades, HA and scale-to-zero individually, including durable state/workers; reconcile #42/#120 and split into separate stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E07 — Committed events, replay and transport contracts

**Wave/timing:** Delivery. Next — after required foundation paths.

**Outcome:** Other backend features can depend on committed, replayable changes.

**Starting point:** Transactional domain-event outbox exists, but is tied to event publishing configuration and is not a client replay/changefeed contract.

**Prerequisite contracts:** ATOM-E02, ATOM-E03, ATOM-E04

#### ATOM-E07-S01 — Record committed changes independently of AMQP

**Actor:** backend component. **Outcome:** Capture changes even without an external broker.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Define enabled change capture independently of transport/publisher configuration.
- [ ] Rolled-back changes emit no committed event; retry/crash tests preserve the selected mutation-event contract.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E07-S02 — Version one resource-change envelope

**Actor:** backend component. **Outcome:** Interpret events without depending on audit log structure.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E07-S01.

Acceptance criteria:

- [ ] Include stable event identity, tenant/resource scope, operation and compatible payload/version semantics.
- [ ] Document order, visibility and deletion behavior; consumers reject unsupported versions rather than guessing.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E07-S03 — Provide a commit-safe replay cursor and resync

**Actor:** backend component. **Outcome:** Reconnect consumers without claiming incomplete history is complete.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E07-S02.

Acceptance criteria:

- [ ] Qualify snapshot-to-stream handoff and cursor order under concurrent commits.
- [ ] Expired/out-of-scope cursors require explicit resync and cannot disclose another tenant's changes.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E07-S04 — Publish authority changes and bound retention/lag

**Actor:** backend component. **Outcome:** Invalidate access and keep backlog growth controlled.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E07-S02, ATOM-E04-S04.

Acceptance criteria:

- [ ] Record supported policy, membership, principal status, tenant lifecycle and relevant token changes.
- [ ] Define retention, lag monitoring and slow-consumer behavior; an event is not a permanent authorization grant.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E08 — Authorized realtime and synchronization

**Wave/timing:** Delivery. Next — after required foundation paths.

**Outcome:** App frontends receive current authorized updates with defined reconnect behavior.

**Starting point:** No client subscription/reactive query guarantee was found in the audit; broker events alone do not provide it.

**Prerequisite contracts:** ATOM-E02, ATOM-E03, ATOM-E04, ATOM-E05, ATOM-E07

#### ATOM-E08-S01 — Subscribe to one bounded authorized resource stream

**Actor:** app user. **Outcome:** See current changes without manual refresh.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E07-S01, ATOM-E07-S02, ATOM-E07-S03, ATOM-E04-S01.

Acceptance criteria:

- [ ] Authenticate/authorize subscription, replay and each delivered event under current tenant/principal authority.
- [ ] Two tenants and disallowed records remain isolated; payload and buffering are bounded.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E08-S02 — Invalidate live data when access changes

**Actor:** app user. **Outcome:** Stop receiving and displaying protected state after revocation.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E08-S01, ATOM-E07-S04, ATOM-E04-S04.

Acceptance criteria:

- [ ] Define and measure a revocation bound for policy/membership/disable/freeze/token changes.
- [ ] Client removes or invalidates no-longer-visible state; reconnect cannot replay forbidden history.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E08-S03 — Reconnect, resync and maintain one reactive query

**Actor:** app user. **Outcome:** Keep a visible result correct through disconnects and filter changes.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E08-S01, ATOM-E03-S02, ATOM-E07-S03.

Acceptance criteria:

- [ ] Reconnection handles duplicates, gaps, stale cursors and slow clients explicitly.
- [ ] One supported filter/order/page handles entering/leaving results and deletions; split transport recovery from reactive-query implementation.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E08-S04 — Add presence and later offline conflict handling

**Actor:** app user. **Outcome:** Support collaborative and disconnected experiences deliberately.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Story prerequisites:** ATOM-E08-S03.

Acceptance criteria:

- [ ] Presence has scoped visibility, expiry and tenant boundaries.
- [ ] Specify offline write/conflict rules before implementation; presence, collaboration and offline sync are separate refined stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E09 — Files, resumable upload, media and CDN

**Wave/timing:** Delivery. Next — after required foundation paths.

**Outcome:** Apps can store and deliver large/media files reliably and with appropriate access.

**Starting point:** Files, multiple storage adapters, signed links, quotas and ranges exist. Resumable upload, image transformation and CDN need new contracts.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E04, ATOM-E06

#### ATOM-E09-S01 — Qualify existing file mutation and cleanup behavior

**Actor:** app user. **Outcome:** Avoid surprising failures on an already exposed file path.

**Type/priority/timing:** story; P0; Immediate if the launch exposes files. **State:** draft backlog.

**Existing work:** [#130](https://github.com/absmach/atom/issues/130). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Triage #130 against current code, including multipart cancellation/cleanup and post-commit responses.
- [ ] Measure relevant failures and preserve DB/blob consistency; fix confirmed launch-path blockers without labelling every follow-up critical.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E09-S02 — Resume one interrupted upload safely

**Actor:** app user. **Outcome:** Continue a large transfer without restarting it.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E09-S01, ATOM-E04-S01.

Acceptance criteria:

- [ ] Authorize creation, part/offset updates, completion and cancellation within one app-scoped session.
- [ ] Enforce quota/size/expiry, idempotent finalization and abandoned-upload cleanup.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E09-S03 — Define signed delivery, versions and revocation

**Actor:** app user. **Outcome:** Make file links obey an explicit access and replacement contract.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E09-S01.

Acceptance criteria:

- [ ] Choose expiry/revocation and file-version binding; current signed URL semantics are qualified rather than assumed.
- [ ] Replacement, deletion and cache invalidation cannot serve a wrong tenant or unintended blob version.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E09-S04 — Add bounded image transforms and public/private CDN delivery

**Actor:** app user. **Outcome:** Deliver app media efficiently without bypassing permissions.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E09-S03.

Acceptance criteria:

- [ ] Qualify one image preset with size/format/resource/SSRF limits.
- [ ] Define separate public/private cache keys, authorization and invalidation; split transformer and CDN qualification.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E10 — Durable jobs and schedules

**Wave/timing:** Delivery. Next — after required foundation paths.

**Outcome:** Backend work survives restarts and exposes an understandable result.

**Starting point:** Internal workers/outbox exist; they are not a general app-facing job and scheduling product.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04

#### ATOM-E10-S01 — Enqueue and claim a durable job with a lease

**Actor:** app operator. **Outcome:** Run requested work after a process failure.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

Acceptance criteria:

- [ ] Store app, operation identity and invocation authority durably.
- [ ] Lease/fencing and recovery prevent a stale worker from committing protected job transitions.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E10-S02 — Retry bounded work and make side effects idempotent

**Actor:** app operator. **Outcome:** Retry failures without duplicating business effects.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E10-S01.

Acceptance criteria:

- [ ] Define timeouts, backoff, maximum attempts and an inspectable terminal failure.
- [ ] Use provider/business idempotency and reconciliation where needed; local job deduplication does not imply exactly-once external effects.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E10-S03 — Inspect, cancel and replay jobs with limits

**Actor:** app operator. **Outcome:** Operate background execution safely.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E10-S02.

Acceptance criteria:

- [ ] Show redacted run history and explicit cancel/replay semantics.
- [ ] Enforce current invocation authority, per-app concurrency and execution budgets.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E10-S04 — Schedule one recurring operation

**Actor:** app operator. **Outcome:** Run work on a predictable schedule.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E10-S02.

Acceptance criteria:

- [ ] Define timezone, daylight-saving behavior, overlap and missed-run policy.
- [ ] Restart and clock-boundary tests show the declared schedule and operation idempotency behavior.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E11 — Managed actions, business rules and isolated functions

**Wave/timing:** Execution. Next — after the required event, job and authority contracts.

**Outcome:** Atom executes authoritative application-specific behavior behind its managed interface.

**Starting point:** Saved custom endpoints are not hosted customer code. Deno embedding is a runtime option to evaluate, not an isolation guarantee.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04, ATOM-E06, ATOM-E10

#### ATOM-E11-S01 — Expose one authoritative built-in business action

**Actor:** AI app-building platform. **Outcome:** Keep business invariants out of untrusted frontend state.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E03-S03, ATOM-E04-S04.

Acceptance criteria:

- [ ] Define one server-validated input, state transition and result under app-scoped authority.
- [ ] Concurrency and repeat requests cannot violate the selected action's invariant.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E11-S02 — Run a versioned reviewed handler or bounded rule

**Actor:** AI app-building platform. **Outcome:** Extend an app without a separately deployed backend server.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E11-S01, ATOM-E10-S01, ATOM-E01-S05.

Acceptance criteria:

- [ ] Bind invocation to a permitted principal, tenant, purpose and supported capability version.
- [ ] No unscoped admin/raw-database escape; reviewed handler and expression-language work are separate implementation stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E11-S03 — Evaluate a Deno runtime provider

**Actor:** AI app-building platform. **Outcome:** Choose a maintainable execution and isolation contract.

**Type/priority/timing:** spike; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S01.

Acceptance criteria:

- [ ] Spike documents embedding versus managed worker/provider, deployment overhead, language compatibility and operational cost.
- [ ] Specify CPU/memory/time/network/filesystem/secret limits and hostile-code trust boundaries; prototype results do not equal production isolation.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E11-S04 — Qualify one isolated customer-code profile

**Actor:** AI app-building platform. **Outcome:** Run less-trusted extensions without compromising other apps.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Story prerequisites:** ATOM-E11-S03, ATOM-E11-S02, ATOM-E06-S03.

Acceptance criteria:

- [ ] Enforce resource/egress/credential boundaries outside code-controlled checks.
- [ ] Demonstrate cross-app isolation, crash recovery, cancellation, audit and compatible upgrades; large work must be split before Ready.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E12 — Workflows, webhooks and integrations

**Wave/timing:** Execution. Next — after the required event, job and authority contracts.

**Outcome:** Apps coordinate asynchronous multi-step behavior through managed workflows.

**Starting point:** No general durable app-workflow runtime was established; engine/provider composition is a product choice.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E04, ATOM-E07, ATOM-E10

#### ATOM-E12-S01 — Deliver a signed outbound webhook

**Actor:** app operator. **Outcome:** Notify an external service reliably.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E10-S02, ATOM-E01-S05, ATOM-E04-S04.

Acceptance criteria:

- [ ] App-scoped signatures, bounded retry/idempotency and inspectable delivery status are defined.
- [ ] Validate destinations/egress and redact secrets; retries do not bypass current invocation authority.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E12-S02 — Receive and reconcile one provider callback

**Actor:** app operator. **Outcome:** Handle external outcomes despite duplicates or out-of-order delivery.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E10-S02, ATOM-E01-S05.

Acceptance criteria:

- [ ] Verify provider signatures and scope; deduplicate expected repeated callbacks.
- [ ] Reconcile missing/out-of-order outcomes with provider state and expose final status.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E12-S03 — Execute a durable two-step workflow

**Actor:** app operator. **Outcome:** Continue a process across restarts and partial failures.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E12-S02, ATOM-E10-S02, ATOM-E04-S04.

Acceptance criteria:

- [ ] Persist step identity/state and retry-safe effects; define cancellation and compensation for the chosen flow.
- [ ] Extend with one timer or approval wait and version/replay rules through separate refined stories.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E12-S04 — Offer connectors and AI/visual workflow authoring

**Actor:** app operator. **Outcome:** Let builders configure supported processes.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Story prerequisites:** ATOM-E12-S03.

Acceptance criteria:

- [ ] Qualify one connector's capabilities, private credentials, lifecycle and licensing.
- [ ] Authoring uses the same versioned workflow contract; evaluate engine embedding/commercial terms before adoption.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E13 — Durable notifications and mobile/desktop delivery

**Wave/timing:** Execution. Next — after the required event, job and authority contracts.

**Outcome:** Users receive relevant durable notices across supported foreground and background channels.

**Starting point:** Existing mail/PKI notification paths are not a general app inbox and multi-channel notification product.

**Prerequisite contracts:** ATOM-E02, ATOM-E04, ATOM-E07, ATOM-E10

#### ATOM-E13-S01 — Store and read an authorized notification inbox

**Actor:** app user. **Outcome:** See notices after reconnecting or opening another device.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E07-S03, ATOM-E04-S04.

Acceptance criteria:

- [ ] Durable app/recipient-scoped records support deduplication and read/unread state.
- [ ] All list/count/update operations preserve tenant and recipient authority.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E13-S02 — Send one transactional email template

**Actor:** app user. **Outcome:** Receive a supported notification through email.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E13-S01, ATOM-E10-S02, ATOM-E01-S05.

Acceptance criteria:

- [ ] Record provider acceptance, delivery/bounce status where supplied, and retry decisions.
- [ ] Use scoped templates/preferences/secret references; provider acceptance does not promise inbox placement or reading.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E13-S03 — Register one push target and preference policy

**Actor:** app user. **Outcome:** Receive allowed background notices.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E13-S01, ATOM-E10-S02, ATOM-E01-S05.

Acceptance criteria:

- [ ] Qualify one of Web Push, FCM or APNs with consent, token renewal/removal and per-user/device scope.
- [ ] Separate durable inbox state from push signals; minimize payload exposure and enforce preferences/channel budgets.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E13-S04 — Expand channels, templates and delivery operations

**Actor:** app user. **Outcome:** Support additional app experiences without bespoke pipelines.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Story prerequisites:** ATOM-E13-S01, ATOM-E13-S02, ATOM-E13-S03.

Acceptance criteria:

- [ ] Add SMS or another requested channel with provider-specific retry/receipt behavior.
- [ ] Define template versioning, quiet hours, retention and operator failure tooling; refine channels separately.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E14 — Full-text search, vectors and governed AI

**Wave/timing:** Execution. Next — after the required event, job and authority contracts.

**Outcome:** Apps search their permitted information and use AI without crossing authority or spending limits.

**Starting point:** Basic filtering exists; no native FTS/vector/retrieval engine was established in the audit.

**Prerequisite contracts:** ATOM-E01, ATOM-E03, ATOM-E04, ATOM-E06, ATOM-E10, ATOM-E07

#### ATOM-E14-S01 — Search one authorized full-text dataset

**Actor:** app user and app operator. **Outcome:** Find relevant app records efficiently.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E03-S02, ATOM-E04-S02, ATOM-E04-S03.

Acceptance criteria:

- [ ] Define one index/query/highlight contract; only visible fields/results/counts are returned.
- [ ] Publish explicit PostgreSQL/SQLite capabilities and query limits.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E14-S02 — Rebuild and monitor derived search data

**Actor:** app user and app operator. **Outcome:** Recover indexes without treating them as the source of truth.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E14-S01, ATOM-E07-S03, ATOM-E07-S04.

Acceptance criteria:

- [ ] Idempotent indexing catches updates/deletes with observable lag and rebuild behavior.
- [ ] Permission changes cannot expose stale unauthorized results through snippets, counts or caches.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E14-S03 — Query one scoped vector dataset

**Actor:** app user and app operator. **Outcome:** Retrieve permitted semantic context.

**Type/priority/timing:** story; P1; Next. **State:** draft backlog.

**Story prerequisites:** ATOM-E14-S02.

Acceptance criteria:

- [ ] Start with measurable exact scoped retrieval and embedding/model versioning.
- [ ] Evaluate ANN recall and permission/tenant filtering separately; split ingestion, deletion and ranking work.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E14-S04 — Govern model calls, retrieval and AI tools

**Actor:** app user and app operator. **Outcome:** Use supported models and actions under bounded app authority.

**Type/priority/timing:** story; P2; Later. **State:** draft backlog.

**Story prerequisites:** ATOM-E14-S03, ATOM-E04-S04, ATOM-E06-S03.

Acceptance criteria:

- [ ] Provider credentials remain private; attribute costs and enforce budgets before expensive operations.
- [ ] Retrieved chunks, citations, memory, caches and tool execution follow current authority; prompt text cannot grant permissions.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E15 — Enterprise identity federation and directory

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** An organization uses its chosen enterprise identity system for an Atom-backed app.

**Starting point:** OAuth/OIDC login support is a starting point, not a qualified enterprise federation and directory product.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E04, ATOM-E05

#### ATOM-E15-S01 — Qualify one inbound enterprise OIDC provider

**Actor:** organization administrator. **Outcome:** Use organization login in the selected app.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E02-S01, ATOM-E02-S02.

Acceptance criteria:

- [ ] Bind issuer/subject and tenant membership explicitly; validate issuer, audience, nonce/state and redirect behavior.
- [ ] Account linking and access removal are explicit; the same email alone does not merge independent app identities.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E15-S02 — Support one SAML provider profile

**Actor:** organization administrator. **Outcome:** Connect a customer requiring SAML.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E02-S01, ATOM-E02-S02.

Acceptance criteria:

- [ ] Select bindings/metadata/assertion validation, clock/replay protection and identity mapping.
- [ ] Qualify against one real IdP and negative cases; split protocol and interoperability work.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E15-S03 — Define JIT and directory provisioning

**Actor:** organization administrator. **Outcome:** Add and remove organization membership consistently.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E15-S01.

Acceptance criteria:

- [ ] JIT creation and role/group mapping require explicit tenant policy.
- [ ] One SCIM/directory lifecycle is idempotent; deprovisioning removes current session/data authority as declared.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E15-S04 — Operate enterprise auth policies and key rotation

**Actor:** organization administrator. **Outcome:** Keep enterprise login reliable through policy changes.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E15-S03.

Acceptance criteria:

- [ ] Qualify IdP signing-key rotation and one session/factor policy.
- [ ] Document recovery, audit and logout boundaries; do not claim global logout without testing the connected IdP behavior.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E16 — Atom as an identity provider and opt-in multi-app SSO

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** Customers can explicitly share login among trusted apps while preserving independent-app defaults.

**Starting point:** Atom's tokens/JWKS and inbound OAuth do not by themselves establish a complete interoperable OIDC issuer.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E04, ATOM-E05

#### ATOM-E16-S01 — Decide the multi-app trust and identity model

**Actor:** platform administrator. **Outcome:** Offer SSO without breaking tenant-local accounts.

**Type/priority/timing:** spike; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E02-S01.

**Existing work:** [#99](https://github.com/absmach/atom/issues/99). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Write an opt-in trust model covering identity ownership, tenant mapping, consent and account linking.
- [ ] Preserve #99 independent app identities by default; sharing an email is not authorization to link.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E16-S02 — Register OIDC clients and issuer metadata

**Actor:** platform administrator. **Outcome:** Let trusted apps discover a supported identity endpoint.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E16-S01.

Acceptance criteria:

- [ ] Define exact redirect URIs, client type, issuer/discovery/JWKS, audiences and key rotation.
- [ ] Metadata and client registration are one slice; this alone is not a finished OIDC provider.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E16-S03 — Implement authorization-code and PKCE flow

**Actor:** platform administrator. **Outcome:** Authenticate an eligible client under a standard protocol.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E16-S02.

Acceptance criteria:

- [ ] Validate code/client/redirect binding, PKCE, single-use expiry, state/nonce responsibilities and token audience.
- [ ] Separate consent, session/logout and refresh scopes into small stories with appropriate negative tests.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E16-S04 — Qualify interoperability and session boundaries

**Actor:** platform administrator. **Outcome:** Use SSO across real supported clients.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E16-S03, ATOM-E02-S03.

Acceptance criteria:

- [ ] Exercise two client implementations and relevant protocol conformance checks.
- [ ] Demonstrate login, consent, unlinking, revocation and declared logout behavior without sharing unrelated app permissions.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E17 — Commerce module and providers

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** AI platforms generate stores whose backend enforces real commercial invariants.

**Starting point:** Generic records and coordination primitives are not a complete Shopify/Medusa-like commerce backend.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04, ATOM-E06, ATOM-E10

#### ATOM-E17-S01 — Choose one commerce provider and source-of-truth contract

**Actor:** merchant and customer. **Outcome:** Deliver a coherent store rather than inconsistent duplicated data.

**Type/priority/timing:** spike; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S01.

Acceptance criteria:

- [ ] Compare native module and Medusa/Shopify provider paths, versions, merchant isolation, licensing and operating cost.
- [ ] Specify ownership of catalog/prices/inventory/orders/payments and plan failure/reconciliation boundaries.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E17-S02 — Expose catalog, pricing and cart operations

**Actor:** merchant and customer. **Outcome:** Browse and prepare a purchase using authoritative totals.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E17-S01, ATOM-E03-S02.

Acceptance criteria:

- [ ] Support one catalog/variant/currency/price and cart contract.
- [ ] Calculate permitted prices/discount/tax/shipping totals server-side; split features rather than trust browser totals.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E17-S03 — Qualify inventory, checkout, payment and order transitions

**Actor:** merchant and customer. **Outcome:** Sell stock without double allocation or duplicate financial effects.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E17-S02, ATOM-E03-S03, ATOM-E10-S02.

Acceptance criteria:

- [ ] Concurrent buyers, repeat checkout and duplicate/out-of-order provider events preserve the selected inventory/payment/order invariants.
- [ ] Split reservations, expiry, checkout, authorization/capture and reconciliation into independent stories before Ready.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E17-S04 — Add fulfillment, returns, refunds and merchant operations

**Actor:** merchant and customer. **Outcome:** Operate the complete selected store lifecycle.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E17-S03.

Acceptance criteria:

- [ ] Model cancellation, fulfillment, physical returns, restocking and financial refunds as distinct reconciled states.
- [ ] Qualify merchant/customer isolation and full recovery of the selected domain/provider state; split each transition.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E18 — Devices, telemetry and IoT/IIoT

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** AI platforms generate applications connected to real devices and their managed data.

**Starting point:** Device/service identity, PKI and broker authorization are useful foundations, not a complete telemetry/historian platform.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E04, ATOM-E06, ATOM-E07

#### ATOM-E18-S01 — Qualify device enrollment, certificate rotation and broker scope

**Actor:** device fleet operator. **Outcome:** Trust devices and retire access predictably.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Existing work:** [#38](https://github.com/absmach/atom/issues/38). Reconcile and reuse; do not duplicate.

Acceptance criteria:

- [ ] Qualify current enrollment, renewal, revocation and broker rules; reconcile #38 against current source.
- [ ] One device cannot publish or subscribe outside its declared scope.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E18-S02 — Ingest telemetry through one protocol adapter

**Actor:** device fleet operator. **Outcome:** Store trustworthy measurements from actual devices.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E18-S01, ATOM-E07-S02.

Acceptance criteria:

- [ ] Bind tenant/device identity on the server and preserve timestamp, units/schema and quality where supplied.
- [ ] Bound ingest rate, size and replay/deduplication behavior; select MQTT/HTTP/another real adapter explicitly.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E18-S03 — Query a retained historian and scoped rules

**Actor:** device fleet operator. **Outcome:** View useful history without mixing device data.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E18-S02, ATOM-E03-S02.

Acceptance criteria:

- [ ] Define retention, aggregation/downsampling, query ranges and current device/data authority.
- [ ] Qualify one rule/event path and its late/out-of-order data semantics.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E18-S04 — Reconcile device state and acknowledge commands

**Actor:** device fleet operator. **Outcome:** Distinguish requested actions from actual equipment outcomes.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E18-S02, ATOM-E10-S02, ATOM-E04-S04.

Acceptance criteria:

- [ ] Maintain desired/reported state with explicit reconciliation and stale-data status.
- [ ] Commands require scoped authority, correlation, expiry and device acknowledgement; API acceptance is not proof of execution.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E19 — Supervisory SCADA, alarms and edge

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** AI platforms generate supervisory applications with trustworthy operational state.

**Starting point:** These are proposed domain capabilities requiring industrial/edge qualification beyond browser realtime.

**Prerequisite contracts:** ATOM-E06, ATOM-E08, ATOM-E10, ATOM-E18

#### ATOM-E19-S01 — Connect one industrial data source

**Actor:** site operator. **Outcome:** Display measurements with quality and provenance.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E18-S02.

Acceptance criteria:

- [ ] Qualify one OPC UA/industrial adapter profile with timestamp, quality and source identity.
- [ ] Expose disconnection, stale data and reconnect behavior explicitly.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E19-S02 — Manage a durable alarm and acknowledgement

**Actor:** site operator. **Outcome:** Track actionable operational conditions across sessions.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E19-S01, ATOM-E10-S02, ATOM-E08-S01.

Acceptance criteria:

- [ ] Define one alarm state machine, severity, activation/clear/ack and history.
- [ ] Current site/role authority applies to delivery, acknowledgement and audit; split evaluation from operator UI APIs.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E19-S03 — Authorize and track one supervisory command

**Actor:** site operator. **Outcome:** Control permitted equipment through a verified execution path.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E18-S04, ATOM-E04-S04.

Acceptance criteria:

- [ ] Validate role/site, command parameters, expiry and acknowledgement.
- [ ] Represent timeout/rejection/unknown outcome distinctly; a successful API response cannot stand in for physical execution.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E19-S04 — Qualify local outage and edge behavior

**Actor:** site operator. **Outcome:** Keep required local operations functioning during cloud loss.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E19-S01, ATOM-E19-S02, ATOM-E19-S03.

Acceptance criteria:

- [ ] Define local state/control ownership, store-forward/replay and reconnect conflict handling.
- [ ] Rehearse site/network failures with the selected hardware; safety and deterministic-control guarantees need their own qualified execution path.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E20 — Cloud resource providers and reconciled control plane

**Wave/timing:** Expansion. Later — pull forward for an explicit customer requirement.

**Outcome:** AI platforms generate cloud dashboards backed by actual infrastructure operations.

**Starting point:** App records and permissions do not allocate compute, networks or storage by themselves.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04, ATOM-E06, ATOM-E10

#### ATOM-E20-S01 — Define one provider's resource and credential contract

**Actor:** cloud tenant operator. **Outcome:** Map app operations to real provider authority.

**Type/priority/timing:** spike; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S01.

Acceptance criteria:

- [ ] Select one compute/network/storage resource type and app-scoped provider identity.
- [ ] Specify ownership, quotas, source of truth, cost exposure and failure behavior.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E20-S02 — Provision and inspect one real resource

**Actor:** cloud tenant operator. **Outcome:** Show actual running infrastructure state.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E20-S01, ATOM-E01-S04, ATOM-E10-S02.

Acceptance criteria:

- [ ] Idempotently request one resource and record its provider identity.
- [ ] Inspect observed provider state; a local row claiming running is not sufficient.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E20-S03 — Reconcile desired and observed state

**Actor:** cloud tenant operator. **Outcome:** Recover partial provisioning, drift and retries.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E20-S02.

Acceptance criteria:

- [ ] Use retries, leases/fencing and explicit pending/ready/failed states.
- [ ] Handle delayed responses, duplicate requests and provider-side drift without cross-tenant changes.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

#### ATOM-E20-S04 — Update and delete with retention and usage control

**Actor:** cloud tenant operator. **Outcome:** Operate resources safely through their full lifecycle.

**Type/priority/timing:** story; P2; Later; customer-driven. **State:** draft backlog.

**Story prerequisites:** ATOM-E20-S03, ATOM-E06-S03.

Acceptance criteria:

- [ ] Define finalizers, dependency order and explicit retained/destructive policies for one resource.
- [ ] Qualify provider outages, quota/cost limits and usage reconciliation; split resource families and lifecycle transitions.

**Size/refinement:** Unestimated draft; split before Ready if larger than two days.

### ATOM-E21 — Headless CMS and content publishing

**Wave/timing:** Delivery. Next — core content models and delivery after shared data/permission contracts; media, editorial and other extensions follow their own prerequisites.

**Outcome:** AI platforms generate content sites and editing interfaces while Atom manages content models, revisions, access and publication.

**Starting point:** Proposed CMS capability. Shared data, authorization and file foundations are planning inputs; this addition does not establish a complete existing CMS implementation.

**Prerequisite contracts:** ATOM-E01, ATOM-E02, ATOM-E03, ATOM-E04, ATOM-E05, ATOM-E06.

**Optional extension contracts:** ATOM-E07, ATOM-E09, ATOM-E10, ATOM-E12. Apply these only to the relevant story.

#### ATOM-E21-S01 — Define typed content models, rich text and relationships

**Actor:** AI app-building platform. **Outcome:** Declare pages, posts and other content through Atom configuration.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E01-S02, ATOM-E03-S01, ATOM-E03-S02, ATOM-E04-S02.

Acceptance criteria:

- [ ] Version one content-type contract with typed required/optional fields, structured rich text, validations and content relationships; extend existing schema machinery rather than create a parallel validator.
- [ ] Apply validation on every supported writer, including batch and management tools; define safe rich-text rendering/markup rules and missing, deleted or unpublished reference behavior.
- [ ] Reject incompatible model changes until a supported migration exists; keep app and environment ownership explicit.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S02 — Manage drafts, revisions, publication and rollback

**Actor:** content editor. **Outcome:** Edit and publish content without accidentally changing the live version.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S01, ATOM-E03-S03, ATOM-E04-S01.

Acceptance criteria:

- [ ] Store explicit content revisions and a published revision pointer; editing a draft leaves the live snapshot unchanged.
- [ ] Publish, unpublish and rollback to an eligible revision use current authority, expected-version concurrency and retry-safe transitions; rollback does not bypass current schema or approval rules.
- [ ] Define content and referenced-asset retention/deletion behavior, including what happens when a published entry is removed.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S03 — Deliver published content and protected previews

**Actor:** site visitor and authorized content reviewer. **Outcome:** Read live content or review a selected draft through the correct access path.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S02, ATOM-E04-S03, ATOM-E03-S02.

Acceptance criteria:

- [ ] Delivery APIs expose only eligible published revisions and fields; anonymous lists, counts, references and caches cannot disclose drafts or another app's data.
- [ ] Draft preview authority is app/environment/revision scoped, expiring and separately authorized; private preview responses cannot populate public caches.
- [ ] Define pagination, reference resolution and publication/unpublication cache invalidation. Optional search integrations must apply the same current publication and visibility rules.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S04 — Apply editorial roles and revision-bound approvals

**Actor:** content owner. **Outcome:** Control who may write, review and publish each content type.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S02, ATOM-E04-S03, ATOM-E04-S04.

Acceptance criteria:

- [ ] Express author/editor/publisher access through Atom's shared permission engine on management, list, revision, preview and publish paths.
- [ ] Approval belongs to a specific revision and locale; edits invalidate the relevant approval, and publishing checks current permissions and app/tenant state.
- [ ] Verify that direct API calls, batches or delegated actors cannot bypass required approval; define self-approval and role separation for the selected policy.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S05 — Schedule one-off publication and unpublication

**Actor:** content publisher. **Outcome:** Release or withdraw an approved revision at a specified time.

**Type/priority/timing:** story; P2; Later extension; pull forward for a scheduled-content requirement. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S02, ATOM-E21-S04, ATOM-E10-S01, ATOM-E10-S02, ATOM-E10-S03.

Acceptance criteria:

- [ ] Extend the selected job/scheduler contract for one-off publish/unpublish, timezone interpretation, cancellation and rescheduling; existing recurring scheduling alone is not assumed sufficient.
- [ ] Persist the target revision and operation identity; retries, downtime and competing immediate edits do not publish an unintended revision.
- [ ] Recheck current authority, tenant state and any required approval at execution, and record skipped, failed and completed outcomes.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S06 — Localize content and manage slugs and SEO metadata

**Actor:** content editor. **Outcome:** Publish supported language variants with predictable URLs and metadata.

**Type/priority/timing:** story; P2; Later extension; pull forward for multilingual sites. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S01, ATOM-E21-S02, ATOM-E21-S03.

Acceptance criteria:

- [ ] Model locale relationships, allowed locale variants, scoped slug uniqueness, canonical URLs and SEO fields as validated content data.
- [ ] Define per-locale revision, approval and publication state plus explicit fallback rules; fallback cannot expose draft, unpublished or restricted content.
- [ ] Return structured metadata through delivery APIs for the generated frontend to render; Atom does not need to own page themes or HTML presentation.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S07 — Organize media and bind content to asset versions

**Actor:** content editor. **Outcome:** Reuse assets with descriptions and predictable publication behavior.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S01, ATOM-E09-S01, ATOM-E09-S03.

Acceptance criteria:

- [ ] Reuse Atom file identity, permissions, cleanup and delivery contracts for scoped media organization, metadata, alt text and content references.
- [ ] Define asset-version replacement, missing/deleted references and publication eligibility; published content cannot accidentally expose private assets or change to an unintended replacement blob.
- [ ] Media transforms and CDN support reuse E09 as separately qualified extensions; a basic content/media library does not require the whole CDN subsystem.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S08 — Emit committed content changes and integrate webhooks

**Actor:** connected site or external service. **Outcome:** React to actual content publication and withdrawal.

**Type/priority/timing:** story; P2; Later extension; selected event or webhook consumer. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S02, ATOM-E07-S02, ATOM-E12-S01.

Acceptance criteria:

- [ ] Emit versioned app/environment/content/revision/locale events only for committed transitions; define retry, deduplication and ordering behavior.
- [ ] Reuse signed webhook delivery and scoped secret references; public events/payloads cannot leak draft bodies or protected fields.
- [ ] Specify how consumers invalidate derived caches or rebuild content indexes, including withdrawal and permission changes; event receipt is not a permanent read grant.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S09 — Configure CMS through AI tools and generate the editing interface

**Actor:** AI app-building platform. **Outcome:** Build a content site and editor using Atom as the managed CMS backend.

**Type/priority/timing:** story; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S03, ATOM-E01-S04, ATOM-E05-S03, ATOM-E05-S06.

Acceptance criteria:

- [ ] Extend AppSpec and selected management tools to declare a supported content profile, permissions, publication rules and media options; expose capability versions and unsupported-feature errors.
- [ ] The AI platform builds the frontend and editing interface against runtime/management bindings; operator credentials remain private, and routine content reads/writes require no per-request LLM.
- [ ] Qualify app/environment selection and dry-run/idempotent updates for the CMS operations; existing MCP capabilities are extended only where the selected client actually requires them.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

#### ATOM-E21-S10 — Qualify a generated content site and CMS recovery

**Actor:** site owner and Atom operator. **Outcome:** Operate one supported CMS profile with demonstrated data and access guarantees.

**Type/priority/timing:** qualification; P1; Next — after the selected CMS foundation contracts. **State:** draft backlog.

**Story prerequisites:** ATOM-E21-S03, ATOM-E21-S07, ATOM-E21-S09, ATOM-E06-S01.

Acceptance criteria:

- [ ] Exercise a generated blog or documentation site: create content, edit a draft, preview, publish, refresh/restart and update the frontend while preserving its live content; test visitor/editor/other-app access.
- [ ] Export and restore the selected profile's models, entries, revisions, publication state, matching configuration/keys and referenced assets in isolation. Preserve locale/approval state and pending job identity/cancellation rules where those features are exposed.
- [ ] Declare the supported profile explicitly; qualify editorial, scheduling, localization, webhook, search and CDN extensions separately before offering them as production capabilities.

**Size/refinement:** Unestimated draft; split work larger than two days before Ready.

## 9. Reuse existing issues

These 13 Atom issues were found open during planning. Their open state is a tracker fact, not proof that no related implementation exists. The first story reconciles source, branches, PRs and deployed behavior. Link an existing issue to the relevant epic; do not clone it or silently attach it to competing parent workstreams.

| Existing issue | Scope to reconcile |
| --- | --- |
| [#110](https://github.com/absmach/atom/issues/110) | Single-source account email: prevent identity inconsistencies and preserve verified changes |
| [#131](https://github.com/absmach/atom/issues/131) | Feature: transactional, tenant-scoped migrations of resource data |
| [#130](https://github.com/absmach/atom/issues/130) | Follow-up: file storage multipart cleanup, mutation consistency and observability |
| [#123](https://github.com/absmach/atom/issues/123) | Post-#113: object coordination review follow-ups |
| [#121](https://github.com/absmach/atom/issues/121) | Invitation resend flag is ignored and existing invitation states reset by upsert |
| [#122](https://github.com/absmach/atom/issues/122) | Config-managed service token rotation is additive; retired tokens remain active |
| [#120](https://github.com/absmach/atom/issues/120) | Feature: Add Neon serverless PostgreSQL support |
| [#112](https://github.com/absmach/atom/issues/112) | Extend profiles to groups and resources with explicit applicability and attribute validation |
| [#99](https://github.com/absmach/atom/issues/99) | Feature: tenant-local human identities for app-per-tenant isolation |
| [#100](https://github.com/absmach/atom/issues/100) | Feature: Add rotating refresh tokens for session authentication |
| [#81](https://github.com/absmach/atom/issues/81) | Bug: Missing GraphQL playground |
| [#38](https://github.com/absmach/atom/issues/38) | Atom Certs need some love |
| [#42](https://github.com/absmach/atom/issues/42) | Feature: Support Serverless Postgres (Scale-to-Zero) in Atom via sqlx Connection Pool Configuration |

Preserve the #99 `feature/tenant-local-identities` integration workflow unless that workstream has changed. The current #110 scope is canonical email consistency and preservation of verified changes; its withdrawn report/remediation requests are not reintroduced here. #123 contains follow-ups, not a blanket assertion of a current release-blocking transaction defect.

## 10. How to put this into GitHub

1. Create one initiative tracking issue, or reuse an existing equivalent.
2. Create only missing epic parents after reconciling existing workstreams; link them from the initiative.
3. Reuse existing issues. Open the immediate stories that do not already have an issue; keep distant draft stories in this document until refined.
4. Put task checkboxes and acceptance criteria inside each story. Give an independently owned task a separate issue only when useful.
5. Use one project status field for the workflow. Add a small set of type, priority and area labels; do not create multiple competing status systems.

Suggested types: epic, story, bug, spike, qualification. Suggested priorities: P0, P1, P2. Areas can follow the capability groups above. A planning document does not need every future story published as an issue now.

The JSON file is a structured interchange draft, not a GitHub API importer. Nothing has been posted, assigned or scheduled by writing these files.

## 11. Source and status boundaries

- Local main inspected by the companion audit: `75ead4434c99ae04405a5b20f6fa44969debacbf`.
- Live remote revision recorded by that audit: `99672ec2602fb5fae926d9491309c8005bf37e04`.
- Current production deployment and full feature interoperability have not been certified by this planning task.
- Companion research links source evidence and official technical documentation. Existing issue links above are planning inputs.
- Roadmap priorities and the workflow are recommendations; acceptance criteria must be refined against the actual implementation.

