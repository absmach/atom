# Atom: universal backend direction and seven-day paid-launch plan

Document date: 19 November 2026. Original research: 2 November 2026.
Audience: one engineer working with AI assistance.
Requested outcome: a production launch for paying customers within seven days.

Actionable follow-up: the [roadmap and implementation backlog](atom-roadmap-and-backlog-2026-11-19.md)
organizes this research into one initiative, 21 epics and 94 story drafts,
with an ordered immediate queue, acceptance criteria and dependencies. Use that
backlog for work ordering; the timing ranges in this research remain indicative.

Deployment follow-up: the [AWS Lambda and Fly Machines plan](atom-serverless-deployment-plan-2026-11-19.md)
defines shared runtime roles, storage and job ownership, provider-specific limits
and the order for qualifying Fly stop/start and Lambda HTTP deployments.

Final product clarification: AI platforms generate frontend applications. Atom
provides the complete backend platform consumed by those applications. Coverage
includes headless CMS, commerce, CRM, IoT/IIoT, supervisory SCADA and cloud-provider applications.
No separately generated backend server should be required per application.
The platform still declares schemas, permissions and business behavior through
Atom's tools/configuration; Atom executes and operates that behavior.

This document is a proposal based on a read-only source audit and current primary
documentation. It is not a production readiness certification, benchmark, or
implementation. No application code, credentials, databases, or cloud resources
were changed for this research.

The local checkout inspected was `main` at
`75ead4434c99ae04405a5b20f6fa44969debacbf`. Its cached `origin/main` was seven
commits ahead. A live remote read found
`99672ec2602fb5fae926d9491309c8005bf37e04`, eight commits ahead of local.
Core source was inspected at `9017f9c`; the additional live commit changes OAuth
verification recovery and does not change those backend primitives. Atom links
below pin the live revision. The checkout was not pulled or switched.

**Recommendation.** Build Atom into a permission-centered application platform
for people, teams, devices, services, and AI agents. Make application development
easy while keeping authorization consistent across every data-delivery and
execution path. The primary integration customers are AI app-building platforms
such as Atomic, Lovable and Base44. Their agents should create and operate the
backend automatically; end users describe applications rather than configure a
backend manually. Offer the first platform/customer a supported, explicitly bounded
production integration. All five proposed subsystems, broad application compatibility, and their
operational guarantees cannot responsibly be delivered by one engineer in one
week. The longer roadmap below describes how to reach that direction.

Scope clarifications: the desired platform must cover all application categories,
explicitly including ecommerce stores comparable to Shopify/Medusa. AI platforms
must be able to generate those applications on Atom. This is not an agreement to
restrict the product to a developer-facing toolkit, CRM or Atomic-only applications.
Keep that broad architecture and include commerce in the reference workloads.
I recommend Atomic as the first integration because its builder/backend lifecycle
can be changed and tested directly. Lovable/Base44 interoperability must be
qualified through their supported integration paths. A bounded first integration
is a delivery recommendation, not a change to the product vision.

**Frontend-only generation is the product contract.** Atom must package the backend
capabilities, execution and operational lifecycle behind one platform interface.
For generated applications, the work should be selecting/configuring those
capabilities and wiring the frontend to them. Application-specific invariants
still need an authoritative implementation inside Atom's modules, workflow engine
or managed runtime. Frontend state alone cannot allocate inventory, approve
refunds, authorize device commands or provision real compute.

The proposed coverage matrix is broader than the original five additions:

| Application category | Backend behavior Atom must provide/manage | Specialized execution behind the interface |
| --- | --- | --- |
| CRM/business apps | Typed records, relations, access rules, search, approvals and notifications | Data/query and workflow modules |
| Headless CMS/content sites | Content models, rich text, revisions, previews, editorial permissions, publication, locales and media | CMS module reusing shared data/auth/files; scheduling and event/webhook extensions |
| Ecommerce | Catalog, stock reservations, server totals, checkout, payments, orders and returns | Commerce module/provider with qualified invariants |
| IoT/IIoT | Device identity, telemetry, protocol integration, history, rules and command acknowledgement | Broker/protocol adapters, historian and device/edge provider |
| Supervisory SCADA | Live values with timestamp/quality, historian, alarms/acknowledgement and authorized commands | Qualified industrial connectivity and local execution where required |
| Cloud provider console | Resource lifecycle, provisioning, quotas, usage, billing and desired/observed state | Controllers/providers driving actual compute, networks and storage |
| Other/new domains | Supported data, business rules, events and service integrations | Versioned modules/providers or a managed extension runtime |

This is a proposed target matrix, not a statement that current Atom implements
these complete backends. Keep all categories in the architecture while publishing
the actual capability and qualification status of each release.

**CMS roadmap addition (19 November 2026).** ATOM-E21 defines content models,
draft/published revision separation, protected previews, editorial approval,
one-off scheduled publication, localization/SEO, media organization and content
APIs/events. Atom manages this backend; the AI platform generates the website and
editing interface. Core CMS follows the shared app/data/permission contracts.
Media, scheduling and event/webhook extensions depend on their selected file, job
and event contracts. This is a new planning addition, not a refreshed source audit
or a claim that these CMS features already ship.

A universal platform needs an extension mechanism for rules not anticipated by
its built-in modules. A versioned expression/workflow language or managed function
runtime can supply it without making the AI builder generate and deploy another
backend service. The backend definition remains real application logic even when
the interface presents it as declarative configuration.

For SCADA, distinguish supervisory live updates from deterministic equipment
control. Protocol adapters must handle the actual device path, data quality,
commands and acknowledgement. Installations requiring local operation through a
network outage or bounded control deadlines need a qualified edge/controller
execution path. Atom can manage that path as part of its product; a browser stream
does not create those properties.
[OPC UA capabilities](https://opcfoundation.org/about/opc-technologies/opc-ua/),
[OT timing/reliability context](https://csrc.nist.gov/pubs/sp/800/82/r3/final),
[cloud-managed local execution example](https://docs.aws.amazon.com/greengrass/).

For an AWS-like application, distinguish the cloud dashboard/control plane from
the running services. Resource APIs and workflows must actually allocate compute,
networks and storage through providers, then reconcile observed status and failures.
Creating a database row saying a VM is running is not provisioning a VM. The
provider engines/infrastructure can be components managed behind Atom's product
interface; universal coverage does not require rebuilding every engine in its
Rust API process.
[AWS control and data planes](https://docs.aws.amazon.com/whitepapers/latest/aws-fault-isolation-boundaries/control-planes-and-data-planes.html).

**What Atom already has.** Its foundation is materially stronger than a generic
identity-only description suggests. The current source supports the following:

| Area | Confirmed capability | Boundary to preserve in product claims |
| --- | --- | --- |
| Identity | People, devices, services, workloads and applications; passwords, keys/tokens, OAuth/OIDC, certificates; Google/GitHub/Apple integration | No native MFA, passkeys or SAML implementation was found in this audit |
| Permissions | Online RBAC/ABAC, deny precedence, tenant/type/object/group scopes, token ceilings | This is application-level authorization, not PostgreSQL row-level security |
| Application data | Resources with arbitrary kinds and JSON attributes, ownership, grouping and soft deletion | Not yet a full typed relational/collection engine |
| Coordination | Conditional atomic batches, object revisions, idempotency receipts and fenced leases | Not arbitrary SQL transactions spanning external services/files |
| APIs | GraphQL, gRPC and selected REST; saved GraphQL-backed endpoints | Saved endpoints are not hosted user functions |
| Events | Transactional domain-event outbox with optional AMQP publishing | Not client subscriptions or automatically maintained live query results |
| Files | Local/S3-compatible/GCS/Azure storage, streaming, signed URLs, quotas, ETags/ranges and cleanup | No resumable protocol, integrated image transformer or CDN was found |
| Developer access | Admin UI, machine-readable contracts and MCP on current remote main | A standalone public application SDK/product CLI was not found |
| Operations | PostgreSQL/SQLite adapters, migrations, health checks, graceful shutdown, metrics and optional Redis | Managed recovery, elastic multi-replica operation and scale-to-zero are not established production guarantees |

Sources: [current feature overview](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/README.md),
[coordination contract](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/apidocs/object-coordination.md),
[MCP boundaries](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/docs/content/docs/operations/mcp.mdx),
[operating model](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/docs/content/docs/operations/stateless.mdx).

In particular, `commitObjectChanges` already provides all-or-nothing batches of
1–100 constrained object operations, expected-revision checks and seven-day
idempotency receipts. Preserve this work and expose it well through the SDK.
Ordinary mutations remain unconditional unless clients choose the batch API.

**What to learn from competitors.** These products optimize for different
developer experiences. This is a capability comparison, not a benchmark or a
claim that every feature is equally available in cloud and self-hosted editions.

| Platform | Most relevant strength | Semantics/operating distinction | Lesson for Atom |
| --- | --- | --- | --- |
| Supabase | PostgreSQL, SQL tooling, RLS, generated APIs, storage, functions and integrations | Broadcast, Presence and database changes are distinct realtime services; self-hosting does not reproduce every managed feature | Make standard data operations and deployment contracts predictable |
| Convex | Typed server functions, transactional mutations and automatically reactive queries | Dependency-tracked live queries provide substantially more than a row-event stream | Optimize the complete developer loop, including consistent UI updates |
| PocketBase | Small deployment, SQLite, collections, relations, rules, files and SSE | Record subscriptions; single-server orientation; current docs retain a pre-1.0 production-critical caveat | Keep installation and administration understandable |
| Appwrite | Broad integrated backend: typed data, functions, auth, media and messaging | Permission-aware WebSocket resource events; current data APIs include transactions | Offer one coherent API/SDK instead of disconnected components |
| Firebase | Mobile SDKs, Firestore listeners/offline behavior, FCM, managed infrastructure | Listener updates and offline transactions have specific semantics and cost boundaries | Treat mobile lifecycle, reconnect and delivery as first-class concerns |
| Parse Server | Object APIs, SDKs, object/class permissions, LiveQuery, push and Cloud Code | Query enter/leave/delete events and application permissions need explicit handling | Study mature end-to-end SDK and application behavior |
| Hasura | Generated GraphQL over databases with permission predicates and field controls | Permissions can be pushed into database queries | Authorization-aware list/search planning matters as much as individual checks |
| Directus | Administrative data experience and event-driven visual Flows | Its workflow permissions and elevated execution are a separate security surface | A usable operations UI and versioned configuration are valuable product work |

Evidence: [Supabase realtime](https://supabase.com/docs/guides/realtime/subscribing-to-database-changes),
[Supabase self-hosting](https://supabase.com/docs/guides/self-hosting),
[Convex architecture](https://docs.convex.dev/understanding/overview),
[PocketBase](https://pocketbase.io/docs/),
[Appwrite realtime](https://appwrite.io/products/realtime),
[Appwrite transactions](https://appwrite.io/docs/products/databases/tablesdb/transactions),
[Firestore listeners](https://firebase.google.com/docs/firestore/query-data/listen),
[Parse LiveQuery](https://docs.parseplatform.org/js/guide/#live-queries),
[Hasura permissions](https://hasura.io/docs/2.0/auth/authorization/permissions/),
[Directus Flows](https://directus.com/docs/guides/flows/).

Strong permissions are not exclusive to Atom. Supabase RLS, Hasura row/column
policies, Appwrite resource permissions and PocketBase rules are substantial
competitors. Atom's promising advantage is the combination of human/device/service
identity, PKI, delegated authority, online authorization, portable deployment and
clear explanations. Demonstrate that combination with real applications rather
than claiming general superiority from a feature checklist.

Several current details change the old comparison:

- Atom now has MCP; the public SDK/CLI gap is a separate issue.
- Convex Auth is still explicitly beta in current official documentation; some
  Next.js server/SSR support is experimental. This does not describe all external
  identity integrations available to Convex applications. [Current status](https://docs.convex.dev/auth/convex-auth).
- Appwrite and PocketBase have transactional APIs. Atom also has constrained
  atomic object batches. A comparison saying any of them simply has no
  transactions is misleading. [PocketBase API](https://pocketbase.io/docs/api-records/).
- Supabase already offers TUS resumable uploads and image transformations;
  image transforms have a paid-plan boundary. Appwrite SDK chunking does not by
  itself establish durable resume after a browser/process restart.
  [Supabase uploads](https://supabase.com/docs/guides/storage/uploads/resumable-uploads),
  [transforms](https://supabase.com/docs/guides/storage/serving/image-transformations),
  [Appwrite uploads](https://appwrite.io/docs/products/storage/upload-download).
- PocketBase's GitHub archive is a repository move, not evidence that development
  stopped. Its documentation still explicitly qualifies production-critical use.
  [Repository notice](https://github.com/pocketbase/pocketbase).

**The missing foundation before the five requested additions.** Add a deliberate
application-data contract and developer experience to the roadmap. A universal
backend needs defined schemas, relationships, indexes, constraints, migrations,
query semantics, pagination and SDK behavior. New sockets or a JavaScript runtime
do not supply those contracts.

The source exposes several specific boundaries:

1. Resource JSON is not validated using the entity profile system. Entity profiles
   already provide schemas, but resources do not expose that same profile/version
   contract. [Inputs](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/graphql/types/mod.rs#L1985-L2001),
   [resource writes](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/authz/resources/mod.rs#L67-L113).
2. Resource creation currently requires tenant/platform write or manage authority.
   Design per-collection create rules before offering fine-grained browser-side
   collection writes. [Current gate](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/graphql/resources.rs#L208-L217).
3. Authorized resource listing conservatively includes unconditional allows and
   excludes matching denies. It is not an arbitrary contextual-ABAC query
   compiler. A conditional policy can therefore behave differently between a
   contextual decision and a collection listing. [Listing implementation](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/authz/repo/storage/visibility/postgres.rs#L844-L885).
4. IDs inside JSON are not automatically database foreign keys. Define reference
   ownership, same-tenant constraints, uniqueness and deletion behavior. Existing
   aliases are not a generic unique-field system. [Resource schema](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/migrations/001_initial.sql#L493-L523).
5. A typed wrapper is insufficient if callers can bypass it using another public
   mutation. Validate in the shared write paths, including batches, or use a
   deliberately private/server-mediated deployment that prevents bypass. Keep
   workload validation separate from permission evaluation.

The proposed data layer should version its collection schemas and permitted
indexes, document its supported query operators, enforce bounded pagination,
offer optimistic concurrency and idempotent writes, and provide an explicit
backend-capabilities response. Add field-level projections where the product
actually requires them; object-level access to a JSON document is not automatic
field-level access control. Preserve Atom's existing shared authorization engine.

The first TypeScript SDK should make login/session recovery, tenant selection,
authorized reads, conditional mutations, private files and structured errors easy.
Generate transport types from contracts, then add a small ergonomic application
layer for generated code. The AI builder installs/configures it; ordinary users
should not need to write integration code. Publish reference generation flows.
Mobile and other language SDKs follow the platform's generation targets;
generating clients alone does not prove correct mobile lifecycle behavior.

**The product interface is an AI-builder integration.** Define two contracts with
separate authority and lifecycle:

| Interface | Caller and purpose | Required operations |
| --- | --- | --- |
| Build/control interface | The app builder's platform service and authorized agent | Inspect capabilities, provision an app backend, plan/apply schemas and permissions, configure identity/files, manage secret references, inspect errors, verify persistence, promote compatible changes |
| Runtime interface | The generated web/mobile/desktop frontend | Sign in, execute authorized queries/mutations, use files, subscribe to supported updates and invoke scoped business operations |

These are proposed contracts, not claims that Atom's existing MCP implements all
of them. Existing MCP and API contracts are useful foundations. Keep platform
deployment authority separate from app-user authority: generated browser code
must never receive the builder's provisioning/admin credential. The model should
operate only on the selected project/environment under explicit capability limits.

The intended lifecycle is:

```mermaid
flowchart LR
    U[User describes application] --> B[AI builder]
    B --> T[Atom management tools / MCP]
    T --> P[Validated backend plan]
    P --> E[App backend and environment]
    B --> G[Generated frontend and runtime bindings]
    G --> A[Published application]
    A --> R[Atom runtime APIs]
    R --> E
```

Ordinary application traffic uses the generated runtime bindings directly. It
does not require an LLM/MCP call for each record read, button click or upload.
AI work is used during generation, changes and explicitly AI-powered app features.

The builder contract should include a versioned declarative backend specification
with schemas, indexes, policies, supported business operations and secret
references. Treat this as an Atom AppSpec rather than a separate generated backend
server: it selects Atom capabilities and declares authoritative actions/workflows,
events, integrations, deployment/edge needs and environment behavior. Atom's
managed modules and runtime execute it. Tools should inspect capabilities before
generating a plan; unsupported
queries/functions must produce structured errors rather than silently falling back
to mock data. Plan inspection and dry-run behavior must be strict and testable.
Retries need idempotency and expected-version checks. Error responses should
carry stable codes, useful paths and retry guidance so the builder can repair
mistakes without guessing or reading unrelated tenant data.

Preview and production need explicit identifiers, separate credentials/data
boundaries, and versioned promotion/migration behavior. An app regeneration must
preserve existing production data. Destructive changes need a declared lifecycle
and owner-facing review behavior; a preview/dry-run flag must never be ignored.
Keep secrets out of model context, generated browser bundles and tool logs.

Atom's current MCP is not evidence of universal client compatibility. The reviewed
implementation does not provide every ecosystem authentication/transport feature;
verify the target builder's requirements, including how it authenticates and
selects project/environment.
[Current MCP limitations](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/docs/content/docs/operations/mcp.mdx#L260-L272).

Current external-platform documentation also makes a distinction that matters:

- Lovable custom MCP provides build-time tools/context and is not itself part of
  the published app. Runtime custom REST connectors/API integrations use a
  different path. An Atom MCP connection alone does not wire a generated app's
  data/auth/storage runtime to Atom.
  [Custom MCP](https://docs.lovable.dev/integrations/custom-mcp),
  [custom connectors](https://docs.lovable.dev/integrations/create-connector),
  [API integrations](https://docs.lovable.dev/integrations/any-api).
- Base44 likewise separates custom MCP for AI chat from runtime backend-function
  and workspace OpenAPI integrations. It also offers its own managed backend as
  a standalone service used through the same SDK as its generated apps.
  [MCP connections](https://docs.base44.com/documentation/account-and-billing/setting-up-a-custom-mcp),
  [runtime integrations](https://docs.base44.com/documentation/integrations/using-custom-integrations),
  [backend service](https://docs.base44.com/developers/backend/overview/backend-service-basics).

These support an integration research path, not an announced Atom partnership or
proof that either platform allows its built-in backend to be natively replaced.
First qualify Atomic end to end; then qualify each external connector separately.
Measure prompt-to-working-backend success, manual setup steps, actual persistence,
permission-test failures, repair attempts, latency and generation cost. The user's
experience should be a working published app, not instructions to configure Atom.

**Realtime, notifications and delivery queues.** Treat these as separate contracts:

| Capability | What the user receives | Correctness requirement |
| --- | --- | --- |
| Connected-client changes | Record events or invalidation hints | Current permissions, reconnect behavior, bounded buffering |
| Reactive queries | A maintained query result, including entries leaving its filter | Query dependencies, ordering/pagination, deletes and consistent snapshots |
| Durable inbox | Notifications the user can fetch later | Persistent state, unread/read state, tenant/recipient authorization |
| Job delivery | Work retried after failures | Durable claiming, idempotency, retry limits and failure inspection |
| OS push | A signal on a backgrounded/closed app | FCM/APNs/Web Push integration, permission prompts, device registration and provider responses |

A WebSocket cannot replace mobile push when the operating system has suspended
the application. Appwrite Messaging and Firebase FCM are useful reference designs.
Keep push content minimal and retrieve sensitive/current content through Atom's
authorized API. Receiving a provider acknowledgement does not guarantee that a
person saw the notification. [Appwrite Messaging](https://appwrite.io/docs/products/messaging),
[FCM delivery behavior](https://firebase.google.com/docs/cloud-messaging/understand-delivery),
[Web Push](https://www.w3.org/TR/push-api/).

For Atom, use committed outbox events as the basis for later delivery workers,
but first define a dedicated client-change envelope. Current broker events are
audit-style envelopes; updates and deletes do not provide a complete row-change
protocol. Outbox insertion is currently coupled to AMQP being configured.
Decouple recording from transport selection before relying on it for standalone
notifications. [Current outbox configuration and envelope](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/events/mod.rs#L11-L50).

For the first general realtime iteration, support bounded record subscriptions
or carefully authorized invalidation plus refetch. Specify what happens after
missed retention: require a fresh authorized snapshot. Permission changes, group
membership, tenant freeze, token/session revocation and deletes must remove
previously visible data without waiting for an unrelated row mutation. Do not
forward raw broker details, authorize only on connection establishment, or leak
other users' activity through broad invalidation topics.

Choose SSE for a narrowly server-to-client stream if it fits the client SDKs;
choose WebSockets when bidirectional presence/collaboration justifies them. Both
need secure authentication, connection limits, backpressure and replay policy.
SSE's `Last-Event-ID` mechanism does not implement a replay store for the server.
Snapshot/watermark sequencing must be commit-safe; an increasing ID allocated
before commit is not automatically a safe replay cursor.
[SSE standard](https://html.spec.whatwg.org/multipage/server-sent-events.html).

Use at-least-once delivery with stable business idempotency keys. Record attempts,
leases/fencing, backoff, terminal failure and operator replay. A crash after an
external email/payment call but before acknowledgement can cause a retry. A job
engine's duplicate-trigger protection does not make that external side effect
exactly once. PostgreSQL `SKIP LOCKED` can support workers; SQLite needs its own
single-writer implementation. [PostgreSQL locking](https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE),
[task versus side-effect idempotency](https://trigger.dev/docs/idempotency).

Week-one decision: use existing authorized reads with bounded polling unless an
existing, qualified subscription implementation is available. A new event protocol
should get its own focused release rather than consume recovery/testing time.

**Files, CDN, resumable upload and images.** Keep Atom responsible for ownership,
quotas, permission checks and file metadata. Use specialized components for byte
transfer and image processing. A CDN is a delivery/cache layer, not an upload
protocol or image processor.

The recommended sequence is: qualify current uploads/downloads and cleanup;
introduce resumable sessions; add controlled image presets; then qualify CDN
behavior for public and private content separately.

- Evaluate `tusd` for the TUS protocol. Bind a session to the tenant, principal,
  target, declared size, expiry and quota reservation. Enforce authorization on
  create, resume, status, termination and finalization. A pre-create hook alone
  does not protect every later request. Verify final content and make finalization
  idempotent; clean up expired uploads and abandoned parts.
  [TUS protocol](https://tus.io/protocols/resumable-upload),
  [tusd hooks](https://tus.github.io/tusd/advanced-topics/hooks/).
- Evaluate `imgproxy` behind a controlled gateway. Use bounded presets, source
  allowlists, signed transform requests and pixel/CPU/memory limits. Block
  arbitrary internal URLs and metadata-service access. A valid transform signature
  is not a check of the requesting user's current permission.
  [Signing](https://docs.imgproxy.net/usage/signing_url),
  [configuration](https://docs.imgproxy.net/configuration/options).
- Cache public immutable content by version/hash. For private content requiring
  revocation on new requests, authorize before serving cached bytes. Include tenant,
  blob version and transform in cache identity. Short-lived signed downloads have
  a deliberate bearer-access window; changing Atom permissions does not make the
  object store reauthorize a previously signed URL. Previously downloaded data
  cannot be recalled from clients.
  [S3 signed URLs](https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-presigned-url.html),
  [HTTP private caching](https://www.rfc-editor.org/rfc/rfc9111.html#section-5.2.2.7).

Week-one decision: small private attachments through the existing qualified path.
Add a media subsystem only if it is indispensable to the first contracted flow.

Current Atom signed downloads deserve an explicit caveat: Atom signs its own file
URL with the file ID and expiry. The signature is not bound to a principal or blob
version, and signed access does not rerun the PDP. Replacement retains the file
ID, so an already-issued link can retrieve replacement bytes until it expires.
Document this behavior in the pilot and make version binding/revocation a deliberate
decision in the future delivery design.
[Signing input](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/files/signing.rs#L31-L39),
[signed access and replacement](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/files/mod.rs#L435-L503).

**Functions, jobs and the proposed Deno runtime.** Deno is a plausible future
execution technology, but embedding `deno_core` does not supply a complete
function platform. Core provides the V8 integration and event-loop/module
interfaces; `deno_runtime` supplies more APIs/permissions; the CLI adds much of
the TypeScript/package workflow. The old standalone core repository moved into
the Deno monorepo. [Current architecture](https://github.com/denoland/deno/blob/main/doc/architecture.md).

Keep Atom's API process separate from function execution. A separate Deno process
provides failure containment; arbitrary hostile tenant code additionally requires
qualified OS/VM isolation. Use pinned dependencies, resource/egress limits and
explicitly granted APIs. Deno's official guidance recommends multiple defense
layers for untrusted code. [Security guidance](https://docs.deno.com/runtime/fundamentals/security/).

The execution contract should carry a tenant, explicit effective principal,
immutable handler version, declared capabilities, deadline and idempotency key.
Issue short-lived invocation credentials. Route data operations through Atom;
never provide the customer runtime with shared database or platform-admin
credentials. Reevaluate permissions at execution and retry time. Distinguish
user-delegated work from explicitly authorized service-principal work.

Build in stages: operator-reviewed handlers; HTTP/event/schedule triggers; durable
jobs and inspectable runs; isolated customer-authored functions; durable multi-step
workflows; visual workflow authoring and connectors. A runtime evaluates code. A
workflow platform additionally owns waits, retries, cancellation, credentials,
versioning, step history and upgrades. These are separate engineering projects.

Supabase Edge Runtime is a useful MIT-licensed reference, with distinct main/user
runtimes and limits; its README still qualifies API/configuration stability.
Evaluate it before maintaining a custom embedded runtime. Its availability does
not establish Atom tenant isolation. [Runtime source](https://github.com/supabase/edge-runtime).

Week-one decision: no arbitrary customer code. If a customer needs one piece of
business logic, use a reviewed, versioned handler in a separately supervised
service under a narrowly scoped Atom identity.

**Workflow engines and reuse.** Evaluate one engine after the execution and
authorization contracts are clear. Avoid adopting several orchestration stacks.

| Candidate | Possible later use | Important boundary |
| --- | --- | --- |
| n8n | Operator-built integrations and connector workflows | Customer-configurable workflow authoring needs a commercial agreement under the current FAQ; UI/API/MCP/AI indirection does not remove that restriction |
| Trigger.dev | Code-first TypeScript jobs | Self-hosting introduces a separate control/execution infrastructure; retry-safe side effects still require application design |
| Temporal | Long-running business workflows | Strong workflow model, with substantial operational and replay/versioning learning |
| Restate | Durable backend handlers/state/timers | Source-available license has a specific grant for platforms behind their own interface, and restrictions around direct third-party engine access |
| Windmill | Scripting/workflow platform | Source and distributed binaries have different terms; commercial wrapping is not automatically permitted |

Current n8n guidance allows end users to trigger prebuilt workflows and supply
credentials when they cannot author the workflow logic. Do not generalize this
into either unrestricted embedding or a ban on all customer-owned credentials.
[n8n FAQ](https://docs.n8n.io/n8n-community-license/community-license/license-faq),
[Trigger.dev self-hosting](https://trigger.dev/docs/self-hosting/overview),
[Temporal model](https://docs.temporal.io/workflow-execution),
[Restate license](https://github.com/restatedev/restate/blob/main/LICENSE),
[Windmill license](https://github.com/windmill-labs/windmill/blob/main/LICENSE).

**Search, vectors and AI.** Start with a good structured query contract and
permission-aware full-text search. On PostgreSQL, evaluate its built-in FTS before
adding another search service. Use an explicit SQLite FTS5 implementation where
required; pgvector does not supply SQLite parity.
[PostgreSQL FTS](https://www.postgresql.org/docs/current/textsearch-intro.html),
[SQLite FTS5](https://sqlite.org/fts5.html).

For a concrete semantic-search requirement, begin with exact vector search over
authorized, tenant-scoped rows. Keep authorization in the query/result pipeline
before exposing contents, snippets, counts or final top-k. Atom's conditional
ABAC/listing limitation still needs an explicit supported-policy contract.

Current pgvector documentation warns that shared approximate indexes can let
other tenants affect recall and speed. Use partitioning or separate tables where
tenant isolation requires it, and benchmark filtered recall before adopting ANN.
Simply retrieving global nearest neighbors and filtering unauthorized results
afterward can underfill results and mishandle visibility.
[pgvector filtering and multitenancy](https://github.com/pgvector/pgvector#multitenancy).

Treat an index as a derived projection with rebuild, deletion and ACL-change
handling. For RAG, authorize chunks before providing their text or citations to a
model. Apply the same rules to cached answers and conversation memory. Put
provider adapters, credentials and spending limits around the permission core.
MCP/tool availability is not equivalent to a vector store, workflow engine or a
complete agent platform.

Week-one decision: existing filters for the chosen app. Add search only if the
customer's acceptance test requires it; full-text precedes a general vector/AI
platform.

**Authentication expansion.** First qualify the existing signup, sign-in,
verification, recovery, account-linking, logout and session/token revocation flows.
Current OAuth verification work is directly relevant to the earlier Atomic login
experience. More provider logos do not fix confusing lifecycle behavior.

Then prioritize the first customer's need: TOTP/MFA and recovery for privileged
accounts, passkeys/WebAuthn, and enterprise OIDC/SAML integration as separate
releases. External identity should map through issuer plus subject; matching an
email address alone is not sufficient to grant tenant membership or link an
account. An administrative gateway enforcing MFA is not native MFA for all Atom
users. [OIDC identity rules](https://openid.net/specs/openid-connect-core-1_0.html).

For device-facing use, preserve certificates, enrollment, key rotation and broker
authorization. Keep human session behavior and device identity lifecycle explicit
rather than forcing them into the same browser-login abstraction.

**Commerce is a separate domain layer.** Shopify/Medusa-class requirements extend
the original five-feature list. Generic persistence, realtime and a payment API
do not provide a complete commerce engine. The proposed product has three layers:

Supporting AI platforms that generate ecommerce on Atom does not require every
commerce feature to ship inside the Rust core. Atom's complete product must provide
safe data, coordination, execution and authoritative commerce operations through
managed modules/providers. The generated frontend consumes those operations;
it does not implement trusted checkout or stock rules itself. Machine-readable
commerce kits and engine adapters can supply the backend behavior behind Atom.
The ability to build a store is a different claim from including Shopify's whole
merchant product, themes, channels and operations experience.

| Layer | Responsibility | Examples |
| --- | --- | --- |
| Atom core | Shared identity, permissions, application-data contracts, storage, events, execution and operations | Common foundation for CRM, IoT, commerce, mobile and agent applications |
| Domain modules | Validated business models and coordinated workflows | Commerce: catalog, prices, carts, stock, orders, payments, fulfillment and returns; other domains get their own modules |
| Application experience | Customer/merchant interfaces and integrations | Storefront, merchant dashboard, themes/content, reporting and supported providers |

These layers are packaged/operated behind Atom's backend interface. AI platforms
generate the application frontend and configure the supported backend behavior.
This separation is a proposed architecture. Native Atom commerce modules have not
been implemented or qualified by this research. Medusa's commerce module catalog
and Shopify's separate Admin/Storefront APIs show the scope involved.
[Medusa modules](https://docs.medusajs.com/learn/fundamentals/modules/commerce-modules),
[Shopify architecture](https://shopify.dev/docs/storefronts/headless/bring-your-own-stack).

Commerce needs the following contracts in addition to the platform primitives:

| Area | Minimum domain behavior | Required acceptance evidence |
| --- | --- | --- |
| Catalog | Products, variants/SKUs, options, prices, currency and publication | Storefront exposes the correct variant and server-calculated price |
| Cart/checkout | Cart identity, line validation, discounts, addresses, tax and shipping | Client-tampered totals are rejected or recalculated |
| Inventory | Stock locations, availability, reservations, expiration/release and fulfillment consumption | Two buyers competing for the last unit cannot both complete an unsupported allocation |
| Payment | Provider session, authorization, capture, refund and reconciliation states | Lost browser response and delayed/duplicate provider events do not duplicate payment/order effects |
| Orders | Stable order/line snapshots, lifecycle, cancellation, fulfillment and history | Repeating checkout does not produce another order; operations obey permitted state transitions |
| Returns/refunds | Returned quantities, restocking, refund amounts and provider outcomes | Physical return, stock movement and financial refund are distinct, reconciled operations |
| Merchant/customer access | Store-scoped operators, customer order access and limited integrations | Cross-merchant and customer-to-customer access tests pass on every exposed route |

Use exact money representations with explicit currency and rounding rules. Keep
commerce totals authoritative on the server. Use the engine/provider's payment
state rather than a frontend success redirect. Stable operation IDs and provider
idempotency must cover retries across external boundaries; a database transaction
cannot atomically include a remote card processor.
[Medusa payment flow](https://docs.medusajs.com/resources/commerce-modules/payment/payment-flow),
[payment callbacks](https://docs.medusajs.com/resources/commerce-modules/payment/webhook-events),
[workflow idempotency configuration](https://docs.medusajs.com/learn/fundamentals/workflows/store-executions).

Preserve the full inventory workflow when reusing a commerce engine. Medusa
documents reservation, fulfillment, cancellation and return behavior, and notes
that some alternative order-creation workflows do not reserve inventory. Calling
an order-creation service directly is not proof that a custom checkout preserves
those invariants.
[Reservation lifecycle](https://docs.medusajs.com/resources/commerce-modules/inventory/reservations-lifecycle),
[inventory workflows](https://docs.medusajs.com/resources/commerce-modules/inventory/inventory-in-flows).

Two viable integration paths can accelerate a first real storefront. Select one
for the initial integration rather than building both in the same constrained
week:

- Medusa: retain its commerce APIs/workflows as the source of truth for commerce,
  with Atom supplying qualified identity/authorization and application-specific
  services. Treat its database and runtime as separate components. Its production
  configuration, event/workflow/locking modules and recovery still need validation.
  [Workflow model](https://docs.medusajs.com/learn/fundamentals/workflows),
  [production guide](https://docs.medusajs.com/learn/deployment/general).
- Shopify: use its supported Storefront API and hosted checkout handoff for buyer
  flows, and appropriately scoped Admin API access for merchant integrations.
  Atom can support custom application behavior around that engine. This is an
  integration with Shopify, not an Atom-native replacement for Shopify checkout.
  [Cart and checkout handoff](https://shopify.dev/docs/storefronts/headless/building-with-the-storefront-api/cart/manage),
  [API authorization](https://shopify.dev/docs/apps/build/authentication-authorization).

Keep a single authority for each commerce fact. Do not independently mutate two
copies of stock, prices or orders in Atom and the engine. Treat copied views as
derived data with idempotent updates and reconciliation. Shopify requires signed,
duplicate-safe webhook processing; design reconciliation for missed or reordered
events rather than assuming delivery order or completeness.
[Webhook behavior](https://shopify.dev/docs/apps/build/webhooks),
[verification](https://shopify.dev/docs/apps/build/webhooks/verify-deliveries).

The authorization boundary must be real. Exposing a second engine's privileged
API directly to clients bypasses an Atom gateway's checks. Derive merchant
bindings server-side, keep privileged credentials private, and qualify every
remaining engine API/Admin route. A common SDK or login screen alone does not
establish common authorization.

Medusa explicitly does not natively provide tenant isolation simply by creating
multiple stores. Products, customers, orders and other resources need deliberate
store association. For an initial integration, an existing merchant engine or an
isolated engine/database per merchant is easier to qualify. A shared-engine
multi-merchant product is a separate project.
[Store-module boundary](https://docs.medusajs.com/resources/commerce-modules/store).

Current Medusa licensing also distinguishes MIT core from separately licensed
Enterprise materials. Pin the intended version and check selected modules,
including RBAC-related functionality, before embedding or redistributing it.
[Core license](https://github.com/medusajs/medusa/blob/develop/LICENSE),
[Enterprise boundary](https://github.com/medusajs/medusa/blob/develop/ENTERPRISE-LICENSE.md).

For a commerce-focused seven-day launch candidate, use an existing, qualified
engine arrangement, one real merchant, one defined market/currency and supported
payment/tax/shipping behavior. Keep the engine's existing merchant tools for
operations where appropriate. Prove concurrent last-unit checkout, repeated
completion, interrupted payment, duplicate/out-of-order events, worker restart,
cancellation/refund/return correctness, access isolation and actual recovery.
This validates production commerce through that integration. It does not prove
native Atom commerce or production suitability for every application category.

Publish a capability matrix separating native, integrated, experimental and
unqualified behavior. Add commerce alongside CRM and IoT to reference workloads;
keep the universal platform goal while reporting the evidence for each one
separately. A native commerce engine needs an additional scoped roadmap and its
own release gates beyond the generic backend estimates below.

**Proposed product architecture.** One Atom product can expose one project model,
SDK, configuration contract and permission authority while using specialized
execution/delivery components. The graph shows a target design, not current code.

```mermaid
flowchart TD
    C[Web, mobile, desktop, devices, agents] --> API[Atom API and SDK contracts]
    API --> PDP[Atom identity and permission authority]
    API --> DATA[Versioned data and transaction layer]
    DATA --> DB[(PostgreSQL or supported SQLite)]
    DATA --> OUT[Transactional outbox]
    OUT --> RT[Authorized realtime gateway]
    OUT --> JOB[Durable delivery and job workers]
    JOB --> PUSH[Email, FCM, APNs, Web Push]
    JOB --> RUN[Isolated function execution]
    RUN --> API
    API --> FILE[File authorization gateway]
    FILE --> OBJ[(Object storage)]
    FILE --> MEDIA[Controlled transforms and CDN delivery]
    API --> SEARCH[Authorized search and retrieval]
    OUT --> INDEX[Rebuildable indexing workers]
    INDEX --> SEARCH
```

Every public path must apply the same authority: direct reads, list/search,
downloads/cache hits, stream/replay and server calls. Document which checks occur
at request time, which projections may lag, and which issued bearer URLs remain
valid until expiry. A permission revision/freshness contract can become useful as
the platform grows. SpiceDB's consistency documentation is a useful reference for
the stale-access problem, not a recommendation to replace Atom's engine.
[Consistency reference](https://authzed.com/docs/spicedb/concepts/consistency).

For the first deployment, keep the current operational topology simple. Do not
introduce Redis, a new workflow server, a separate search cluster and a new runtime
at once. A PostgreSQL-backed deployment with external object storage is a useful
default for a new hosted customer if that matches the workload. Existing Atomic
SQLite deployments need a separately supported path; moving their data is not an
incidental launch step. Current documentation does not provide a complete
SQLite-to-PostgreSQL migration/export/import command.
[SQLite limits](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/docs/content/docs/operations/sqlite.mdx#L165-L175).

Keep one core codebase/image and add API/realtime/worker execution roles when
measured demand warrants them. New backend-specific features must have explicit
capabilities and errors. Core schema changes still need paired PostgreSQL/SQLite
migrations and the existing immutable contract updates.

**The seven-day production plan.** The architecture targets all requested
categories, including commerce, through AI app builders. Production qualification
must still name the flows actually exercised. I recommend Atomic as the first
platform integration, using Atom's existing qualified primitives and 2–3 complete
generation-to-runtime flows. A commerce reference can exercise supported engine
integration without claiming a new native commerce engine. The preceding section
lists its extra release tests. Other platforms/application categories remain in
the product scope; qualification of one does not establish all of them.

These are planning estimates for roughly 35–50 focused engineering hours, not a
guaranteed delivery commitment. Protect the final two days. If the customer's
workflow requires a new general-purpose subsystem, reduce the scope or move the
paid launch date rather than remove the qualification gates.

| Day | Main work | Concrete completion evidence |
| --- | --- | --- |
| 1 | Define the Atomic-to-Atom control/runtime contracts, supported generation prompts and backend capability/version contract; pin source | App/project/environment and authority boundaries explicit; unsupported features fail clearly |
| 2 | Provision an app backend and apply a bounded schema/policy plan through machine tools; close only required shared-path gaps | Retried provisioning is idempotent; wrong-project writes and validation bypasses are denied |
| 3 | Wire generated code to runtime auth/data/files through a thin SDK/template | A prompt produces an app that saves data across full refresh without manual backend configuration |
| 4 | Add permission and regeneration tests; verify machine-readable errors and preview boundaries | Cross-tenant denial, scoped tokens, strict dry-run, conflict handling and production-data preservation pass |
| 5 | Qualify publish/promotion and failure diagnostics; configure production recovery | Compatible changes retain real data; DB/files/keys/config can be restored in isolation |
| 6 | Run end-to-end generation benchmarks and the selected commerce/runtime acceptance flows | The generated app uses real Atom APIs; logs and measured operating/cost limits are useful; commerce invariants pass where exposed |
| 7 | Fixes, contingency and bounded production onboarding through Atomic | Supported generation flows pass release gates with no unresolved data-loss or access-control defects |

If the core application already satisfies Day 2, spend the saved time on its
acceptance tests and recovery. Do not automatically fill it with another platform
feature. Use existing authorized reads/polling for week-one UI freshness. Keep
arbitrary user code, generalized live queries, offline writes, media infrastructure
and a new auth stack outside the launch contract.

An AI assistant can draft implementations, SDK bindings, fixtures, documentation
and test matrices, and help inspect failures. It does not replace independent
evidence from integration tests, a restore drill or the first customer's actual
application. Keep security-sensitive changes small enough to inspect.

**Release gates for charging a customer.** Apply feature-specific cases only to
features exposed by the launch; a deferred queue/vector/runtime subsystem does
not need to be built merely to pass this list.

- Authorization matrix: two tenants plus users with different roles; explicit
  deny and scoped-token ceiling; no accidental tenant/group/reference crossover.
- Credential lifecycle: verification/recovery, logout/revocation, disabled user
  and frozen tenant; documented behavior for already-issued signed file URLs.
- Generation and persistence: a prompt provisions the intended app backend;
  generated code uses real runtime APIs. Create/update, full refresh, process
  restart, regeneration and lost-response retry preserve the intended state.
  A mock UI or the model saying "connected" does not qualify this gate.
- Builder authority: strict tool inputs/dry-run behavior; no platform/admin keys
  in client code/model logs; preview cannot write production; retries or app
  selection mistakes cannot modify another project's backend.
- Coordination: conflicting writes fail cleanly; identical idempotency replay
  produces no additional mutation; changed bodies conflict as documented.
- Files, if exposed: unauthorized upload/read is denied; interrupted uploads and
  cleanup do not leak quotas or bytes; restored metadata resolves restored files.
- Events/jobs, if exposed: duplicates, restart, bounded retries and terminal
  failures are visible; revoked authority is reevaluated; reconnect behavior is
  documented and tested.
- Recovery: restore database, object bytes, encryption/PKI/HSM dependencies,
  configuration and compatible application/schema versions in isolation. Preserve
  keys independently. Report measured RPO/RTO; do not advertise invented targets.
- Operating envelope: benchmark the selected hardware, dataset, tenants, queries
  and concurrent clients. Record latency percentiles, failures, queue lag where
  applicable, storage and cost. Enforce the limits actually tested.
- Operations: health/readiness, redacted logs, alerts, rollback instructions,
  support availability, off-machine backups and a documented incident owner.
- Commercial readiness: clear supported features, retention/export/deletion
  behavior, customer terms, data-handling information and an invoicing/payment
  process. Prefer manual onboarding/invoicing for the pilot over another billing
  subsystem. Atomic's Stripe deployment does not establish Atom Cloud billing.

Atom's documentation explicitly qualifies multi-replica behavior, shared rate
limits and best-effort audit durability. Do not sell a high-availability or
complete compliance guarantee that these checks have not established.
[Operational boundaries](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/docs/content/docs/operations/stateless.mdx#L74-L94).

**After the first paid pilot.** Use this dependency order. Sizes are rough
single-engineer planning envelopes for a scoped first production version, not
commitments; they exclude unknown migration, security-review and customer work.

| Phase | Outcome | Indicative effort |
| --- | --- | --- |
| First platform integration | Qualified prompt-to-published-app flows through Atomic on existing primitives | 1 week, conditional on launch gates |
| Builder and data contracts | Schema/policy planning, capability discovery, create semantics, queries/indexes, generated runtime SDK, migration and diagnostics tools | 2–4 engineer-weeks |
| Headless CMS | Typed content, revisions, private previews and delivery; then selected editorial, locale, media and scheduling extensions | Scope and estimate core separately after its shared contracts are qualified |
| Events and notifications | Dedicated change envelope, replay/resync, revocation, durable inbox and selected provider | 2–4 engineer-weeks |
| Storage delivery | Resumable uploads, reliable finalization/cleanup, controlled media presets, private-cache model | 2–3 engineer-weeks |
| Functions and jobs | Reviewed handlers, invocation authority, quotas, retries, logs, then qualified hostile-code isolation | 4–6+ engineer-weeks |
| Search and retrieval | Permission-aware FTS, indexing lifecycle, scoped vectors when demanded | 2–4 engineer-weeks |
| Authentication | Selected MFA/passkey/enterprise requirements with recovery and linking tests | 2–4 engineer-weeks |
| Workflow product | Durable multi-step execution, waits/cancellation/versioning, then editor/connectors | 4–8+ engineer-weeks or an evaluated integration |

This is a roadmap measured in months for one engineer. Shared infrastructure and
existing implementations can shorten parts, while production isolation/recovery
can lengthen them. Do not sum rough estimates into a promised release date.

A universal product should support different workloads through common contracts
and adapters. CRM/SaaS requires relationships and authorization; commerce requires
transactional invariants and payment-side-effect handling; IoT requires device
identity, transport and potentially specialized telemetry storage; offline mobile
requires a synchronization/conflict model. Keep those specialties explicit.
For IoT, reuse the existing broker authorization integration and suitable telemetry
components rather than turning Atom's identity database into every data engine.

**Reuse and dependency traps found during research.** Reuse protocols and focused
components where they reduce maintenance, but examine the exact component license
and operational boundary before embedding it into a competing commercial service.

- Current Convex backend uses FSL with competing-use restrictions and a future
  Apache grant per version. Current PowerSync service has similar competing-use
  restrictions; client SDK licenses are a different question. Source availability
  alone is not permission to repackage either server as Atom's commercial core.
  [Convex license](https://github.com/convex/convex-backend/blob/main/LICENSE.md),
  [PowerSync service license](https://github.com/powersync-ja/powersync-service/blob/main/LICENSE).
- A complete-app recovery promise needs more than a database backup. Supabase
  database backups exclude Storage bytes. Convex backups have separate boundaries
  around code, environment and scheduled functions. Validate Atom's whole recovery
  inventory rather than copying a feature label.
  [Supabase backup scope](https://supabase.com/docs/guides/platform/backups),
  [Convex backup scope](https://docs.convex.dev/database/backup-restore).
- Firebase Extensions is deprecated; its managed service is scheduled to shut
  down on 31 March 2027. Existing deployed functions are not simply switched off,
  but managed update/configuration operations disappear. Avoid choosing that
  legacy extension-management layer for a new image pipeline.
  [Official FAQ](https://firebase.google.com/docs/extensions/faq-and-troubleshooting).
- Instant's current documentation announces service sunset on 31 August 2027.
  Study its developer experience; do not choose that hosted service as a new
  foundational dependency for this launch.
  [Current notice](https://www.instantdb.com/docs/permissions).
- Offline sync is a separate product surface. PowerSync illustrates client-local
  storage, download authorization and backend-validated upload paths; reconnecting
  a socket does not deliver those guarantees.
  [Backend integration](https://docs.powersync.com/configuration/app-backend/setup).

**Immediate next action.** Write the platform capability/qualification matrix for
Atomic, Lovable and Base44: build-time tools, provisioning/schema support, runtime
data/auth/files access, environment lifecycle and external-integration limits.
Define the versioned Atom AppSpec and reference prompts for CRM, commerce,
IoT/SCADA, cloud-provider and mobile applications. The frontend-only generation
contract must map each prompt to real Atom-managed backend operations. Start the
first implementation with Atomic's controllable integration surface, then qualify
external platforms individually. Keep all categories in the product direction;
expand production claims only as their release evidence passes.
