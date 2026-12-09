export type ObjectKind = "entity" | "resource";

export type ChangeOperation = "create" | "update" | "delete" | "check";

export interface ObjectChangeInput {
  objectKind: ObjectKind;
  operation: ChangeOperation;
  id: string;
  tenantId?: string | null | undefined;
  kind?: string | undefined;
  name?: string | null | undefined;
  alias?: string | null | undefined;
  ownerId?: string | null | undefined;
  profileId?: string | null | undefined;
  profileVersionId?: string | null | undefined;
  attributes?: Record<string, unknown> | undefined;
  expectedRevision?: number | undefined;
}

export interface ObjectLeaseInput {
  objectKind: ObjectKind;
  objectId: string;
  holderId: string;
  operation: string;
  ttlSeconds: number;
}

export interface ObjectLeaseGuardInput {
  objectKind: ObjectKind;
  objectId: string;
  holderId: string;
  fence: number;
}

export interface BatchCommitOptions {
  requestId?: string | undefined;
  guards?: ObjectLeaseGuardInput[] | undefined;
}

export interface CommittedObjectResult {
  id: string;
  objectKind: ObjectKind;
  revision: number;
}

export interface CommitObjectChangesResult {
  requestId: string;
  objects: CommittedObjectResult[];
}

export interface ObjectLeaseResult {
  objectKind: ObjectKind;
  objectId: string;
  holderId: string;
  fence: number;
  operation: string;
  expiresAt: string;
}

export interface LeaseReleaseResult {
  released: boolean;
  lease?: ObjectLeaseResult | undefined;
}
