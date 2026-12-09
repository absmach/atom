import { BatchClient } from "./batch.js";
import { AtomError, isRecord } from "./errors.js";
import type { Transport } from "./transport.js";
import type {
  BatchCommitOptions,
  CommitObjectChangesResult,
  ObjectChangeInput,
} from "./types/batch.js";
import type {
  AttributesInFilter,
  AttributeValueType,
  CreateCollectionItemInput,
  CreateResourceInput,
  ListCollectionOptions,
  ListResourcesOptions,
  Resource,
  ResourceList,
  UpdateResourceInput,
} from "./types/resource.js";

const ATTRIBUTE_KEY_RE = /^[A-Za-z_][A-Za-z0-9_]{0,63}$/;
const MAX_ATTRIBUTES_IN_KEYS = 20;
const MAX_ATTRIBUTES_IN_VALUES = 200;
const MAX_ATTRIBUTES_IN_STRING_LEN = 256;

export const RESOURCE_FIELDS = `
  revision
  id
  kind
  profileId
  profileVersionId
  name
  alias
  tenantId
  ownerId
  objectGroupIds
  attributes
  deletedAt
  deletedBy
  createdAt
  updatedAt
  managedBy
`;

const LIST_RESOURCES_QUERY = `
  query ListResources(
    $q: String
    $kind: String
    $tenantId: ID
    $attributesContains: JSON
    $attributesIn: JSON
    $parentGroupId: ID
    $includeDescendants: Boolean
    $deleted: DeletedFilter
    $order: ResourceOrderField
    $orderAttribute: String
    $orderAttributeType: AttributeValueType
    $dir: SortDir
    $limit: Int
    $offset: Int
  ) {
    resources(
      q: $q
      kind: $kind
      tenantId: $tenantId
      attributesContains: $attributesContains
      attributesIn: $attributesIn
      parentGroupId: $parentGroupId
      includeDescendants: $includeDescendants
      deleted: $deleted
      order: $order
      orderAttribute: $orderAttribute
      orderAttributeType: $orderAttributeType
      dir: $dir
      limit: $limit
      offset: $offset
    ) {
      total
      items {
        ${RESOURCE_FIELDS}
      }
    }
  }
`;

const GET_RESOURCE_QUERY = `
  query GetResource($id: ID!) {
    resource(id: $id) {
      ${RESOURCE_FIELDS}
    }
  }
`;

const CREATE_RESOURCE_MUTATION = `
  mutation CreateResource($input: CreateResourceInput!) {
    createResource(input: $input) {
      ${RESOURCE_FIELDS}
    }
  }
`;

const UPDATE_RESOURCE_MUTATION = `
  mutation UpdateResource($id: ID!, $input: UpdateResourceInput!) {
    updateResource(id: $id, input: $input) {
      ${RESOURCE_FIELDS}
    }
  }
`;

const DELETE_RESOURCE_MUTATION = `
  mutation DeleteResource($id: ID!) {
    deleteResource(id: $id)
  }
`;

export function validateResourceAttributeQuery(options: {
  orderAttribute?: string | undefined;
  orderAttributeType?: AttributeValueType | undefined;
  attributesIn?: AttributesInFilter | null | undefined;
}): AttributesInFilter | undefined {
  const { orderAttribute, orderAttributeType, attributesIn } = options;

  if (orderAttribute !== undefined && orderAttribute !== null) {
    if (
      typeof orderAttribute !== "string" ||
      !ATTRIBUTE_KEY_RE.test(orderAttribute)
    ) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message:
          "orderAttribute must be a plain key: letters, digits and underscores, starting with a letter or underscore, at most 64 characters",
      });
    }
  } else if (orderAttributeType !== undefined && orderAttributeType !== null) {
    throw new AtomError({
      code: "BAD_REQUEST",
      message: "orderAttributeType requires orderAttribute",
    });
  }

  if (attributesIn === undefined || attributesIn === null) {
    return undefined;
  }

  if (!isRecord(attributesIn)) {
    throw new AtomError({
      code: "BAD_REQUEST",
      message:
        "attributesIn must be an object mapping attribute keys to arrays of values",
    });
  }

  const entries = Object.entries(attributesIn);
  if (entries.length === 0) {
    return undefined;
  }

  if (entries.length > MAX_ATTRIBUTES_IN_KEYS) {
    throw new AtomError({
      code: "BAD_REQUEST",
      message: `attributesIn accepts at most ${MAX_ATTRIBUTES_IN_KEYS} keys`,
    });
  }

  let totalValues = 0;
  for (const [key, values] of entries) {
    if (!ATTRIBUTE_KEY_RE.test(key)) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message:
          "attributesIn keys must be plain keys: letters, digits and underscores, starting with a letter or underscore, at most 64 characters",
      });
    }

    if (!Array.isArray(values)) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "every attributesIn value must be an array of values",
      });
    }

    if (values.length === 0) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "attributesIn arrays must not be empty",
      });
    }

    for (const item of values) {
      const isScalar =
        item === null ||
        typeof item === "string" ||
        typeof item === "boolean" ||
        (typeof item === "number" && Number.isFinite(item));
      if (!isScalar) {
        throw new AtomError({
          code: "BAD_REQUEST",
          message:
            "attributesIn arrays may only contain strings, finite numbers, booleans or null",
        });
      }
      if (
        typeof item === "string" &&
        [...item].length > MAX_ATTRIBUTES_IN_STRING_LEN
      ) {
        throw new AtomError({
          code: "BAD_REQUEST",
          message: `attributesIn strings may be at most ${MAX_ATTRIBUTES_IN_STRING_LEN} characters`,
        });
      }
    }

    totalValues += values.length;
    if (totalValues > MAX_ATTRIBUTES_IN_VALUES) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: `attributesIn accepts at most ${MAX_ATTRIBUTES_IN_VALUES} values in total`,
      });
    }
  }

  return attributesIn;
}

export class ResourcesClient {
  private readonly transport: Transport;

  constructor(transport: Transport) {
    this.transport = transport;
  }

  async list<TAttrs extends Record<string, unknown> = Record<string, unknown>>(
    options: ListResourcesOptions = {},
  ): Promise<ResourceList<TAttrs>> {
    const normalizedAttributesIn = validateResourceAttributeQuery({
      orderAttribute: options.orderAttribute,
      orderAttributeType: options.orderAttributeType,
      attributesIn: options.attributesIn,
    });

    const tenantId =
      options.tenantId !== undefined
        ? options.tenantId
        : this.transport.getActiveTenantId();

    const variables: Record<string, unknown> = {};
    if (options.q !== undefined) variables.q = options.q;
    if (options.kind !== undefined) variables.kind = options.kind;
    if (tenantId !== undefined && tenantId !== null) {
      variables.tenantId = tenantId;
    }
    if (options.attributesContains !== undefined) {
      variables.attributesContains = options.attributesContains;
    }
    if (normalizedAttributesIn !== undefined) {
      variables.attributesIn = normalizedAttributesIn;
    }
    if (options.parentGroupId !== undefined) {
      variables.parentGroupId = options.parentGroupId;
    }
    if (options.includeDescendants !== undefined) {
      variables.includeDescendants = options.includeDescendants;
    }
    if (options.deleted !== undefined) variables.deleted = options.deleted;
    if (options.order !== undefined) variables.order = options.order;
    if (
      options.orderAttribute !== undefined &&
      options.orderAttribute !== null
    ) {
      variables.orderAttribute = options.orderAttribute;
    }
    if (
      options.orderAttributeType !== undefined &&
      options.orderAttributeType !== null
    ) {
      variables.orderAttributeType = options.orderAttributeType;
    }
    if (options.dir !== undefined) variables.dir = options.dir;
    if (options.limit !== undefined) variables.limit = options.limit;
    if (options.offset !== undefined) variables.offset = options.offset;

    const data = await this.transport.graphql<{
      resources: ResourceList<TAttrs>;
    }>({
      query: LIST_RESOURCES_QUERY,
      variables,
    });
    return data.resources;
  }

  async get<TAttrs extends Record<string, unknown> = Record<string, unknown>>(
    id: string,
  ): Promise<Resource<TAttrs>> {
    const data = await this.transport.graphql<{ resource: Resource<TAttrs> }>({
      query: GET_RESOURCE_QUERY,
      variables: { id },
    });
    return data.resource;
  }

  async create<
    TAttrs extends Record<string, unknown> = Record<string, unknown>,
  >(input: CreateResourceInput<TAttrs>): Promise<Resource<TAttrs>> {
    const tenantId =
      input.tenantId !== undefined
        ? input.tenantId
        : this.transport.getActiveTenantId();

    const gqlInput: Record<string, unknown> = {
      kind: input.kind,
    };
    if (input.id !== undefined) gqlInput.id = input.id;
    if (input.name !== undefined) gqlInput.name = input.name;
    if (input.alias !== undefined) gqlInput.alias = input.alias;
    if (tenantId !== undefined && tenantId !== null) {
      gqlInput.tenantId = tenantId;
    }
    if (input.ownerId !== undefined) gqlInput.ownerId = input.ownerId;
    if (input.profileId !== undefined) gqlInput.profileId = input.profileId;
    if (input.profileVersionId !== undefined) {
      gqlInput.profileVersionId = input.profileVersionId;
    }
    if (input.attributes !== undefined) gqlInput.attributes = input.attributes;

    const data = await this.transport.graphql<{
      createResource: Resource<TAttrs>;
    }>({
      query: CREATE_RESOURCE_MUTATION,
      variables: { input: gqlInput },
    });
    return data.createResource;
  }

  async update<
    TAttrs extends Record<string, unknown> = Record<string, unknown>,
  >(id: string, input: UpdateResourceInput<TAttrs>): Promise<Resource<TAttrs>> {
    const gqlInput: Record<string, unknown> = {};
    if (input.name !== undefined) {
      gqlInput.name = input.name;
    }
    if (input.alias !== undefined) {
      // Preserve explicit `null` so `MaybeUndefined<String>` clears the alias.
      gqlInput.alias = input.alias;
    }
    if (input.profileId !== undefined) {
      gqlInput.profileId = input.profileId;
    }
    if (input.profileVersionId !== undefined) {
      gqlInput.profileVersionId = input.profileVersionId;
    }
    if (input.attributes !== undefined) {
      gqlInput.attributes = input.attributes;
    }

    const data = await this.transport.graphql<{
      updateResource: Resource<TAttrs>;
    }>({
      query: UPDATE_RESOURCE_MUTATION,
      variables: { id, input: gqlInput },
    });
    return data.updateResource;
  }

  async delete(id: string): Promise<boolean> {
    const data = await this.transport.graphql<{ deleteResource: boolean }>({
      query: DELETE_RESOURCE_MUTATION,
      variables: { id },
    });
    return data.deleteResource;
  }
}

export interface CollectionDefaults {
  tenantId?: string | null | undefined;
  profileId?: string | null | undefined;
  profileVersionId?: string | null | undefined;
}

export type CollectionBatchChange<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> = Omit<ObjectChangeInput, "objectKind" | "attributes"> & {
  attributes?: TAttrs | undefined;
};

export class CollectionClient<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> {
  readonly kind: string;
  private readonly resources: ResourcesClient;
  private readonly batchClient: BatchClient;
  private readonly transport: Transport;
  private readonly defaults: CollectionDefaults;

  constructor(
    kind: string,
    transport: Transport,
    defaults: CollectionDefaults = {},
  ) {
    this.kind = kind;
    this.transport = transport;
    this.resources = new ResourcesClient(transport);
    this.batchClient = new BatchClient(transport);
    this.defaults = defaults;
  }

  list(options: ListCollectionOptions = {}): Promise<ResourceList<TAttrs>> {
    const tenantId =
      options.tenantId !== undefined
        ? options.tenantId
        : this.defaults.tenantId;
    return this.resources.list<TAttrs>({
      ...options,
      kind: this.kind,
      tenantId,
    });
  }

  get(id: string): Promise<Resource<TAttrs>> {
    return this.resources.get<TAttrs>(id);
  }

  create(input: CreateCollectionItemInput<TAttrs>): Promise<Resource<TAttrs>> {
    const tenantId =
      input.tenantId !== undefined ? input.tenantId : this.defaults.tenantId;
    const profileId =
      input.profileId !== undefined ? input.profileId : this.defaults.profileId;
    const profileVersionId =
      input.profileVersionId !== undefined
        ? input.profileVersionId
        : this.defaults.profileVersionId;

    return this.resources.create<TAttrs>({
      ...input,
      kind: this.kind,
      tenantId,
      profileId,
      profileVersionId,
    });
  }

  update(
    id: string,
    input: UpdateResourceInput<TAttrs>,
  ): Promise<Resource<TAttrs>> {
    return this.resources.update<TAttrs>(id, input);
  }

  delete(id: string): Promise<boolean> {
    return this.resources.delete(id);
  }

  batch(
    changes: CollectionBatchChange<TAttrs>[],
    options: BatchCommitOptions = {},
  ): Promise<CommitObjectChangesResult> {
    const resolvedDefaultTenantId =
      this.defaults.tenantId !== undefined
        ? this.defaults.tenantId
        : this.transport.getActiveTenantId();

    const normalized: ObjectChangeInput[] = changes.map((change) => {
      const next: ObjectChangeInput = {
        ...change,
        objectKind: "resource",
      };
      if (change.operation === "create") {
        next.kind = change.kind ?? this.kind;
        if (
          change.tenantId === undefined &&
          resolvedDefaultTenantId !== null &&
          resolvedDefaultTenantId !== undefined
        ) {
          next.tenantId = resolvedDefaultTenantId;
        }
        if (
          change.profileId === undefined &&
          this.defaults.profileId !== undefined
        ) {
          next.profileId = this.defaults.profileId;
        }
        if (
          change.profileVersionId === undefined &&
          this.defaults.profileVersionId !== undefined
        ) {
          next.profileVersionId = this.defaults.profileVersionId;
        }
      }
      return next;
    });

    return this.batchClient.commit(normalized, options);
  }
}
