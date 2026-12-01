import { defaultRequestId } from "./config.js";
import { AtomError, isRecord } from "./errors.js";
import type { Transport } from "./transport.js";
import type {
  BatchCommitOptions,
  CommitObjectChangesResult,
  CommittedObjectResult,
  LeaseReleaseResult,
  ObjectChangeInput,
  ObjectKind,
  ObjectLeaseGuardInput,
  ObjectLeaseInput,
  ObjectLeaseResult,
} from "./types/batch.js";

const MAX_CHANGES = 100;
const MAX_GUARDS = 100;
const MIN_LEASE_TTL_SECS = 1;
const MAX_LEASE_TTL_SECS = 600;
const MAX_LEASE_OPERATION_LEN = 80;

const COMMIT_OBJECT_CHANGES_MUTATION = `
  mutation CommitObjectChanges(
    $requestId: ID!
    $changes: [ObjectChangeInput!]!
    $guards: [ObjectLeaseGuardInput!]
  ) {
    commitObjectChanges(
      requestId: $requestId
      changes: $changes
      guards: $guards
    )
  }
`;

const ACQUIRE_OBJECT_LEASE_MUTATION = `
  mutation AcquireObjectLease($input: ObjectLeaseInput!) {
    acquireObjectLease(input: $input)
  }
`;

const RENEW_OBJECT_LEASE_MUTATION = `
  mutation RenewObjectLease($guard: ObjectLeaseGuardInput!, $ttlSeconds: Int!) {
    renewObjectLease(guard: $guard, ttlSeconds: $ttlSeconds)
  }
`;

const RELEASE_OBJECT_LEASE_MUTATION = `
  mutation ReleaseObjectLease($guard: ObjectLeaseGuardInput!) {
    releaseObjectLease(guard: $guard)
  }
`;

const VALIDATE_OBJECT_LEASE_QUERY = `
  query ValidateObjectLease($guard: ObjectLeaseGuardInput!) {
    validateObjectLease(guard: $guard)
  }
`;

function serializeObjectChange(
  change: ObjectChangeInput,
): Record<string, unknown> {
  const out: Record<string, unknown> = {
    objectKind: change.objectKind,
    operation: change.operation,
    id: change.id,
  };
  if (change.tenantId !== undefined) out.tenantId = change.tenantId;
  if (change.kind !== undefined) out.kind = change.kind;
  if (change.name !== undefined) out.name = change.name;
  if (change.alias !== undefined) out.alias = change.alias;
  if (change.ownerId !== undefined) out.ownerId = change.ownerId;
  if (change.profileId !== undefined) out.profileId = change.profileId;
  if (change.profileVersionId !== undefined) {
    out.profileVersionId = change.profileVersionId;
  }
  if (change.attributes !== undefined) out.attributes = change.attributes;
  if (change.expectedRevision !== undefined) {
    out.expectedRevision = change.expectedRevision;
  }
  return out;
}

function normalizeLeaseResult(raw: unknown): ObjectLeaseResult {
  if (!isRecord(raw)) {
    throw new AtomError({
      code: "INTERNAL",
      message: "Unexpected object lease response shape",
    });
  }

  const objectKind = raw.object_kind ?? raw.objectKind;
  const objectId = raw.object_id ?? raw.objectId;
  const holderId = raw.holder_id ?? raw.holderId;
  const fence = raw.fence;
  const operation = raw.operation;
  const expiresAt = raw.expires_at ?? raw.expiresAt;

  if (
    (objectKind !== "entity" && objectKind !== "resource") ||
    typeof objectId !== "string" ||
    typeof holderId !== "string" ||
    typeof fence !== "number" ||
    !Number.isFinite(fence) ||
    typeof operation !== "string" ||
    typeof expiresAt !== "string"
  ) {
    throw new AtomError({
      code: "INTERNAL",
      message: "Unexpected object lease response shape",
    });
  }

  return {
    objectKind,
    objectId,
    holderId,
    fence,
    operation,
    expiresAt,
  };
}

function validateLeaseTtl(ttlSeconds: number): void {
  if (
    !Number.isInteger(ttlSeconds) ||
    ttlSeconds < MIN_LEASE_TTL_SECS ||
    ttlSeconds > MAX_LEASE_TTL_SECS
  ) {
    throw new AtomError({
      code: "BAD_REQUEST",
      message: `ttlSeconds must be an integer between ${MIN_LEASE_TTL_SECS} and ${MAX_LEASE_TTL_SECS}`,
    });
  }
}

export class BatchClient {
  private readonly transport: Transport;

  constructor(transport: Transport) {
    this.transport = transport;
  }

  async commit(
    changes: ObjectChangeInput[],
    options: BatchCommitOptions = {},
  ): Promise<CommitObjectChangesResult> {
    if (changes.length < 1 || changes.length > MAX_CHANGES) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: `changes must contain between 1 and ${MAX_CHANGES} items`,
      });
    }

    const guards = options.guards;
    if (guards && guards.length > MAX_GUARDS) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: `guards must contain at most ${MAX_GUARDS} items`,
      });
    }

    const requestId = options.requestId ?? defaultRequestId();
    const variables: Record<string, unknown> = {
      requestId,
      changes: changes.map(serializeObjectChange),
    };
    if (guards !== undefined) {
      variables.guards = guards;
    }

    const data = await this.transport.graphql<{
      commitObjectChanges: {
        objects?: Array<{
          id: string;
          object_kind?: ObjectKind;
          objectKind?: ObjectKind;
          revision: number;
        }>;
      };
    }>({
      query: COMMIT_OBJECT_CHANGES_MUTATION,
      variables,
      idempotent: true,
    });

    const rawObjects = data.commitObjectChanges?.objects ?? [];
    const objects: CommittedObjectResult[] = rawObjects.map((item) => ({
      id: item.id,
      objectKind: (item.object_kind ?? item.objectKind) as ObjectKind,
      revision: item.revision,
    }));

    return {
      requestId,
      objects,
    };
  }

  async acquireLease(input: ObjectLeaseInput): Promise<ObjectLeaseResult> {
    validateLeaseTtl(input.ttlSeconds);
    if (
      input.operation.length < 1 ||
      input.operation.length > MAX_LEASE_OPERATION_LEN
    ) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: `operation must be between 1 and ${MAX_LEASE_OPERATION_LEN} characters`,
      });
    }

    const data = await this.transport.graphql<{ acquireObjectLease: unknown }>({
      query: ACQUIRE_OBJECT_LEASE_MUTATION,
      variables: { input },
    });
    return normalizeLeaseResult(data.acquireObjectLease);
  }

  async renewLease(
    guard: ObjectLeaseGuardInput,
    ttlSeconds: number,
  ): Promise<ObjectLeaseResult> {
    validateLeaseTtl(ttlSeconds);
    const data = await this.transport.graphql<{ renewObjectLease: unknown }>({
      query: RENEW_OBJECT_LEASE_MUTATION,
      variables: { guard, ttlSeconds },
    });
    return normalizeLeaseResult(data.renewObjectLease);
  }

  async releaseLease(
    guard: ObjectLeaseGuardInput,
  ): Promise<LeaseReleaseResult> {
    const data = await this.transport.graphql<{
      releaseObjectLease: unknown;
    }>({
      query: RELEASE_OBJECT_LEASE_MUTATION,
      variables: { guard },
    });
    const raw = data.releaseObjectLease;
    if (typeof raw === "boolean") {
      return { released: raw };
    }
    if (isRecord(raw) && typeof raw.released === "boolean") {
      return { released: raw.released };
    }
    const lease = normalizeLeaseResult(raw);
    return { released: true, lease };
  }

  async validateLease(guard: ObjectLeaseGuardInput): Promise<boolean> {
    const data = await this.transport.graphql<{ validateObjectLease: boolean }>(
      {
        query: VALIDATE_OBJECT_LEASE_QUERY,
        variables: { guard },
      },
    );
    return data.validateObjectLease;
  }
}
