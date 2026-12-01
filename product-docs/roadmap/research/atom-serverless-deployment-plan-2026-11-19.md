# Atom serverless deployment plan for AWS Lambda and Fly Machines

Date: 19 November 2026. Scope: deployment architecture and proposed work for Atom, with one engineer assisted by AI.

**Decision:** support both providers through one Rust codebase. Start with a normal Fly deployment, qualify traffic-triggered stop/start, then add an AWS Lambda HTTP profile. Keep latency-sensitive identity, native gRPC/device protocols and realtime on warm capacity where their response deadlines require it. Store durable application state independently of ephemeral API instances.

A dedicated Fly Machine with a persistent SQLite volume is a useful additional profile for an individual app. It has different replication, job ownership and recovery requirements from a shared PostgreSQL-backed service. Offering both profiles preserves Atom's universal-backend direction without claiming identical behavior on every deployment target.

## Current source and required changes

The local checkout is `75ead4434c99ae04405a5b20f6fa44969debacbf`; the live main revision read for this plan is `99672ec2602fb5fae926d9491309c8005bf37e04`. The checkout was not updated. Runtime and entrypoint reads on live main confirm the combined process model. Detailed supplementary source inspection used the local/cached-origin baseline; reconcile each implementation change with the selected release revision.

| Area | Current behavior | Required work |
| --- | --- | --- |
| Startup | DB migration, PKI/config/admin bootstrap, signing-key initialization, storage writable probe and configured AMQP connection happen during initialization. | Separate deployment preparation from ordinary service initialization; reduce cold-start dependencies without serving an invalid configuration. |
| Serving | HTTP and gRPC listeners, optional enrollment TLS, and six classes of maintenance workers start together. | Select listeners and worker roles independently. |
| Maintenance | Audit retention, purge, refresh cleanup, outbox publishing, PKI lifecycle and blob deletion use persistent worker loops. | Expose bounded passes and durable triggers; keep a persistent worker where low delivery latency requires it. |
| Keys | First-start key creation checks whether a primary exists, then inserts. Loaded key sets reside in process memory. | Serialize bootstrap, enforce the intended primary-key invariant, and keep warm/frozen instances consistent during rotation. |
| Admission | HTTP rate buckets are process-local; pool limits already exist. | Enforce aggregate limits and budget total connections across instances. Reuse existing controls before adding new ones. |
| Files | Existing proxied uploads can exceed a Lambda request envelope. | Publish explicit profile limits; add direct-upload/finalization support if large uploads are offered. |

Source: [entrypoint](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/main.rs), [runtime](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/runtime.rs), [signing keys](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/keys.rs), [rotation through GraphQL](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/graphql/operations.rs), [rate limiter](https://github.com/absmach/atom/blob/99672ec2602fb5fae926d9491309c8005bf37e04/src/rate_limit.rs).

Existing process-replacement tests are useful starting evidence, but deployment qualification must add simultaneous replicas, platform freeze/wake, provider routing and storage recovery.

## Provider comparison

| Target | Appropriate use | Important boundary |
| --- | --- | --- |
| Fly Machine kept warm | Full Atom server, gRPC, broker authorization, device enrollment and realtime gateways | Normal VM runtime; size and availability still need qualification. |
| Fly Machine with autostop/autostart | Sparse HTTP workloads and selected private app backends | Fly Proxy wakes existing Machines; capacity creation is separate. |
| AWS Lambda Event Functions with default capacity | Bounded HTTP requests and event-triggered jobs | Request/invocation lifecycle and ingress limits require an HTTP-specific profile. |
| Event Functions on Lambda Managed Instances | Measured workloads needing multi-concurrent Rust execution | A different capacity and billing model; newly added scale-to-zero needs cold-wake qualification. |
| Lambda Web Functions | Currently a Node.js HTTP-server product | Current runtime support does not make it a native Atom Rust target. |
| Lambda MicroVMs | Potential future session/sandbox provider | HTTP/2, gRPC and WebSockets are available, but the execution maximum is eight hours; do not treat it as an indefinitely running database/identity VM. |

Rust Event Functions use the AWS runtime client and an OS-only runtime, or an appropriate HTTP adapter. AWS's October 2026 Web Functions product is distinct from Lambda Web Adapter. [Rust on Lambda](https://docs.aws.amazon.com/lambda/latest/dg/lambda-rust.html), [Web Functions](https://docs.aws.amazon.com/lambda/latest/dg/web-functions.html), [MicroVM announcement](https://aws.amazon.com/about-aws/whats-new/2026/06/aws-lambda-microvms/), [execution quotas](https://docs.aws.amazon.com/lambda/latest/dg/gettingstarted-limits.html).

On 17 November 2026, AWS announced automatic scale to and from zero for Managed Instances. Current guidance describes retry/throttling during cold wake; qualify actual wake time and client retry behavior in the chosen account/region. Older cached guidance still describes the previous minimum-capacity restriction. Use the dated release and current origin documentation when implementing. This new option does not change the recommendation to qualify default Event Functions first for sparse interactive HTTP traffic. [Dated AWS release](https://aws.amazon.com/about-aws/whats-new/2026/11/aws-lambda-managed-instances-scale-to-zero/), [scaling guidance](https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances-scaling.html).

## Shared PostgreSQL deployment architecture

```mermaid
flowchart TD
    Frontend[Generated frontend] --> Gateway[Fly Proxy or AWS API Gateway]
    Gateway --> API[Atom API instances]
    API --> DB[(External PostgreSQL)]
    API --> Objects[Private object storage]
    Trigger[External scheduler or durable queue] --> Jobs[Atom worker or bounded job]
    Jobs --> DB
    Jobs --> Objects
    Release[Serialized migration and bootstrap] --> DB
```

The API can sleep while durable state remains available. A worker may remain warm
or be started by a durable trigger. The SQLite profile uses a different ownership
path described below; it does not share one local file across this API pool.

## Portable runtime structure

Keep the authorization engine, business logic, database/storage adapters and contracts shared. Add runtime roles with a compatible default. These commands are proposed interfaces, not existing runnable commands:

```text
atom                 existing combined server behavior
atom api             selected API listeners without maintenance loops
atom worker          persistent delivery and maintenance processing
atom job <kind>      one bounded work pass, deadline, result and retry state
atom migrate         explicit schema upgrade using the correct DB connection
atom bootstrap       serialized installation/configuration preparation
```

The Lambda HTTP profile uses the API role with unsupported listeners disabled. Its readiness must depend on the selected role rather than requiring an absent gRPC listener. Initialize reusable state once per environment when appropriate, but treat database sockets, cached keys and credentials as potentially stale on the next invocation or after resume.

Deployment migration/bootstrap happens before routing traffic. API startup checks the compatible schema/configuration and fails clearly when preparation is missing. A single deployment command does not eliminate the need to serialize concurrent deployments or protect database invariants.

## Data profiles

### Shared service with external PostgreSQL

Use stateless API instances with PostgreSQL and private object storage near the API region. This is the initial horizontally scalable profile. Maintain one bounded connection pool per execution environment and a total database budget across APIs, workers, migrations and operational tools.

For example, 100 environments configured for 20 connections each can permit 2,000 client connections. That is an illustrative capacity calculation, not an observed Atom load. Cap instance/function concurrency and pool size together. Qualify actual SQLx transactions, prepared statements and advisory locks with the chosen pooler. Use a suitable direct connection for migrations where pooled session semantics are incompatible. [Neon pooling semantics](https://neon.com/docs/connect/connection-pooling), [Lambda and RDS](https://docs.aws.amazon.com/lambda/latest/dg/services-rds.html).

Fly Managed Postgres is a persistent managed database option; treat its cluster cost separately from sleeping API capacity. Neon can suspend database compute, but API cold start, database wake and maintenance scans must be measured together. Aurora's zero-ACU mode also has compatibility conditions: RDS Proxy keeps database connections open and prevents automatic pause. Choose a burst-safe warm DB/proxy profile or a separately qualified database-pause profile; do not promise both behaviors from the same configuration. [Fly Postgres](https://docs.fly.io/postgres), [Neon scale to zero](https://neon.com/docs/introduction/scale-to-zero), [Aurora auto-pause](https://docs.aws.amazon.com/AmazonRDS/latest/AuroraUserGuide/aurora-serverless-v2-auto-pause.html).

Atom currently uses a SQL connection interface. Adopting a provider's HTTP data API or JavaScript-only driver would require adapter work; it is not a transparent connection-string change.

### Dedicated app with SQLite and a Fly volume

Run one app-scoped Atom owner with its database on a persistent volume. Keep app identity, stable secrets and database ownership explicit. A volume belongs to one host and attaches to one Machine; cloning the Machine does not create a replicated database. Standard Fly deployment release commands run without attached app volumes, so SQLite migrations need an owner-aware maintenance procedure. [Volumes](https://docs.fly.io/volumes/overview), [deployment configuration](https://docs.fly.io/reference/configuration).

The initial profile remains one owning Atom process. Execute SQLite maintenance through that owner, or pause it and acquire exclusive maintenance ownership. Do not start an independent worker process against the same SQLite file while claiming the already-qualified single-process contract. Separate background workers are straightforward only for the external PostgreSQL profile or another explicitly qualified ownership model.

If the owner is asleep, the scheduler must wake that owning Machine, acquire the
relevant job/ownership lease and run maintenance there. Keep the owner running
until the job finishes; an HTTP trigger returning must not allow autostop to kill
the remaining work. A separate one-off job Machine cannot assume access to the
owner's mounted volume.

Keep encrypted recoverable backups away from the volume's host, including database, referenced blobs, key material/configuration and compatible versions. Fly snapshots help recovery but are not the primary backup strategy. A single volume has a different host-failure availability profile from a replicated managed PostgreSQL service.

### Ephemeral AWS API instances

Use external PostgreSQL and object storage. Lambda local files and `/tmp` can be caches, not the authoritative app database or upload store. An EFS-backed SQLite design would need a separate concurrency/storage qualification; it is excluded from the initial Lambda profile. [Lambda execution lifecycle](https://docs.aws.amazon.com/lambda/latest/dg/lambda-runtime-environment.html).

## Fly deployment plan

First deploy a single warm PostgreSQL-backed Atom service using the existing release image. Qualify ordinary login/OAuth, sessions, data/files and the required transports. Then deploy the role-separated API and worker layout before enabling API sleep.

For the eventual HTTP API role, the core traffic-wake settings are:

```toml
[http_service]
  internal_port = 8080
  force_https = true
  auto_stop_machines = "stop"
  auto_start_machines = true
  min_machines_running = 0
```

This is an illustrative service fragment, not a complete deployment file. Provision Machine capacity separately and set service health, concurrency and startup budgets from measurements. For important low-latency endpoints, keep warm capacity instead. A primary-region minimum does not establish multi-region or host-failure availability. [Fly autostop/autostart](https://docs.fly.io/launch/autostop-autostart).

Private sleeping APIs must be reached through a configured Flycast service or another qualified wake gateway. Direct `.internal`/private-IP connections bypass the wake proxy. gRPC needs a separately qualified service/port, H2C where selected, or an appropriate gateway. Keep actual client-certificate identity intact for enrollment; a caller-supplied identity header is not equivalent to native mTLS. [Flycast](https://docs.fly.io/networking/flycast), [service configuration](https://docs.fly.io/reference/configuration).

Start with `stop`. Qualify `suspend` later against clock synchronization, token/credential expiry, database reconnect and permission/key freshness. Generic Fly boot/resume timing is not an Atom latency guarantee. [Suspend/resume](https://docs.fly.io/reference/suspend-resume).

For realtime, an open WebSocket is not a guarantee against Fly autostop or
capacity consolidation. Clients must handle disconnect/restart, including the
documented `1012` service-restart close, and resume with current authorization and
replay. Disable autostop on capacity that must hold continuous low-latency
connections. [Fly WebSockets](https://docs.fly.io/networking/websockets).

A Machine gives an app a VM execution boundary. Fly's `performance` CPU option provides a larger CPU scheduling allocation than `shared`; it does not mean a dedicated physical host. Choose CPU/RAM after measuring password hashing, concurrent requests and sustained work. [CPU allocation](https://docs.fly.io/machines/cpu-performance).

## AWS Lambda deployment plan

Package the HTTP API profile using AWS Lambda Web Adapter first, preserving the Axum server where practical. Compare a native `lambda_http` package only if it materially simplifies integration or improves measured startup. Neither wrapper solves role separation, durable jobs or shared state automatically. [Web Adapter](https://github.com/aws/aws-lambda-web-adapter), [AWS Rust runtime](https://github.com/aws/aws-lambda-rust-runtime).

Start with API Gateway HTTP API for a qualified buffered CRUD/auth surface. Define ingress route/header/cookie/raw-body behavior, CORS, custom domain and OAuth callback URLs explicitly. Cap Lambda concurrency to protect the database; use bounded pools and the selected VPC/proxy arrangement. Deploy short bounded jobs separately with SQS and an external scheduler. [SQS integration](https://docs.aws.amazon.com/lambda/latest/dg/with-sqs.html).

HTTP API has a 30-second integration timeout, independently of Lambda's maximum
invocation duration. Finish interactive work within that ingress budget or return
a durable operation handle and process it asynchronously. Choose and qualify a
different ingress explicitly for longer streaming operations. [HTTP API quotas](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-quotas.html).

For VPC-connected functions, define outbound networking for OAuth, SMTP/mail and
external providers. Attaching the function to a public subnet does not itself
provide internet access. Select and qualify the appropriate NAT, IPv6 or endpoint
routes and include their costs. [Lambda VPC internet access](https://docs.aws.amazon.com/lambda/latest/dg/configuration-vpc-internet.html).

Default Event Functions have a 15-minute invocation ceiling, 6 MB synchronous request and buffered-response envelopes, and a separate streamed-response allowance. Effective body limits can be lower because of encoding and event metadata. Atom's larger existing file allowance does not override these limits. [Lambda quotas](https://docs.aws.amazon.com/lambda/latest/dg/gettingstarted-limits.html).

If large uploads are required, add scoped direct object-store upload allocation and finalization: enforce tenant/object identity, quota, size, expiry, checksums/metadata and cleanup; verify the completed object before exposing it through Atom. A reusable presigned URL is not a one-use permission token. This is new backend contract work, not an existing automatic Lambda capability. [S3 presigned URLs](https://docs.aws.amazon.com/AmazonS3/latest/userguide/using-presigned-url.html).

Use Lambda REST API response streaming only for a separately selected profile. Current API Gateway REST APIs support `STREAM` proxy responses, including SSE, for bounded durations; request streaming remains unavailable. HTTP API streaming must not be inferred from REST API support. Continuous streams still hold compute resources and require reconnect/replay. [API Gateway streaming](https://docs.aws.amazon.com/apigateway/latest/developerguide/response-transfer-mode.html).

AWS API Gateway WebSockets are another architecture: the managed gateway holds connections while Lambda handles short route invocations. Atom would need connection tracking, dispatch, current-permission enforcement, reconnect and replay. An HTTP wrapper does not expose the existing native gRPC or enrollment listener unchanged. Keep those on warm Machines/containers initially. [WebSocket limits](https://docs.aws.amazon.com/apigateway/latest/developerguide/apigateway-execution-service-websocket-limits-table.html).

Managed Instances supports Rust multi-concurrency and has different lifecycle/timeout rules, including longer eligible asynchronous invocations. Its function adaptation and database budgets must be tested separately. Lambda durable execution currently documents SDKs for other runtimes rather than a Rust SDK; do not make that an assumed prerequisite for Atom jobs. [Managed runtime support](https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances-runtimes.html), [durable runtime support](https://docs.aws.amazon.com/lambda/latest/dg/durable-supported-runtimes.html).

## Work that must survive API sleep

Persist required work before acknowledging it, or complete it within the request. Standard Lambda can freeze between invocations; Fly traffic-based autostop also does not track arbitrary detached work after the response. Graceful shutdown is useful, but cannot replace crash-safe delivery.

Reuse Atom's bounded worker primitives. Durable outbox/job records remain the authority; triggers may repeat or be delayed. If a database mutation and SQS enqueue cannot commit atomically, use an outbox relay or a durable reconciliation sweep. Do not rely only on enqueueing after the SQL commit. Workers need ownership/leases, retry limits, idempotent effects, inspectable failure and deadline-aware exit. SQS delivery is at least once. [Lambda lifecycle](https://docs.aws.amazon.com/lambda/latest/dg/lambda-runtime-environment.html), [SQS behavior](https://docs.aws.amazon.com/lambda/latest/dg/with-sqs.html).

Choose scheduler frequency from the promised notification/expiry latency. A persistent shared worker can be simpler for immediate delivery. Scheduled job Machines or Lambda jobs can handle bounded deferred maintenance. Avoid scanning every sleeping app database continuously: that can eliminate database-idle savings. For device certificate deadlines, include the scheduler delay in the product's timing contract. [Fly task scheduling](https://docs.fly.io/blueprints/task-scheduling).

Native realtime, streaming broker authorization and supervisory/industrial operations have different timing needs from a sparse content API. Offer deployment policy by workload: sleeping API, warm API or warm gateway plus bounded jobs. On Fly, open WebSockets do not guarantee a Machine stays running; clients must handle proxy consolidation/restarts and resume their authorized view. [Fly WebSockets](https://docs.fly.io/networking/websockets).

## Delivery sequence and acceptance criteria

These are proposed work packages under the existing production/deployment epic. Refine each against the chosen release; split work larger than two days before taking it into the execution queue.

| Order | Work package | Completion evidence |
| --- | --- | --- |
| 1 | Define deployment profiles and compatibility | Declare HTTP, gRPC, enrollment, realtime, data/files, maximum bodies, job latency and recovery guarantees per profile; unsupported combinations fail clearly. |
| 2 | Separate runtime roles and initialization | API mode starts only selected listeners; workers and bounded jobs are independent; explicit prepare/migrate/bootstrap runs before traffic; readiness matches the role. |
| 3 | Harden shared key and admission behavior | Simultaneous empty-install starts preserve the intended key invariant; rotation is consistent across warm/frozen instances; shared limits and pool/concurrency budgets hold. |
| 4 | Make required work durable | Duplicate delivery, crash after commit, worker timeout and interrupted external calls cannot silently lose committed work; failures are inspectable and effects use domain/provider idempotency. |
| 5 | Qualify warm Fly and then stop/start | Login/data/files survive restart and idle wake; private routes actually wake; first-request latency and failures are measured; workers meet their deadlines while APIs sleep. |
| 6 | Qualify dedicated SQLite-volume ownership | Stop/wake preserves data; migration/maintenance has exclusive ownership; isolated off-machine restore works; host-loss limitations are explicit. |
| 7 | Add default-capacity Lambda HTTP and jobs | Ingress semantics, cold/warm state, database limits, request deadlines and SQS retries pass; large-file behavior is implemented or explicitly limited. |
| 8 | Qualify each production profile | Run its full supported app flow, restore, load/burst and failure scenarios; compare cost and latency with a warm baseline. |
| Later | Suspend, additional capacity providers and protocol gateways | Independently qualify their clock, lifecycle, protocol and billing behavior before enabling them for customers. |

For one engineer plus AI, a week can target a bounded Fly prototype if existing primitives are adequate. Production timing depends on the concurrency, job-durability and recovery findings; it is not a promise to qualify Fly, Lambda, realtime and device protocols in seven days. Choose the first provider/profile, measure actual throughput, and estimate subsequent stories from those results.

## Qualification and cost measurements

For each selected profile, record first authenticated request and warm request p50/p95/p99; cold burst failures/throttles; database acquisition and total connections; job delay/retry/duplication; key rotation and token expiry after resume; cross-app denial; and complete data/file/key restoration. Test logout, OAuth redirects/cookies, raw webhook bodies and forward-header trust through the actual ingress.

Include failure at the critical boundaries: after committing data but before signalling a worker, after an external side effect but before its receipt, during key rotation with another instance asleep, during deployment, and during volume/database loss. Reuse existing contracts and replacement tests; add provider tests for behavior they do not cover.

Compare the same representative workloads: idle app, intermittent app, steady traffic, connected realtime and scheduled work. Calculate total cost from API CPU/memory/request time, minimum/warm capacity, gateway, database/proxy, storage/backups, queue/scheduler, logs and egress. Sleeping API compute alone is not a zero-cost platform. Use current regional quotes and measured usage; no break-even traffic number is assumed here. [Fly resource pricing](https://docs.fly.io/about/pricing), [Lambda pricing](https://aws.amazon.com/lambda/pricing/).

## Relationship to the roadmap

This plan expands the deployment-mode work already represented by ATOM-E06-S04, with dependencies on the shared control plane, data, permission, file, event and job contracts. It does not add another product epic or change the current ten-story launch queue. The detailed work packages are planning items, not published GitHub issues.

See the [roadmap](atom-roadmap-and-backlog-2026-11-19.md), [structured backlog](atom-roadmap-and-backlog-2026-11-19.json) and [universal backend research](universal-backend-plan-2026-11-19.md).
