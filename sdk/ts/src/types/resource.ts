import type { DeletedFilter, SortDir } from "./auth.js";
import type { FileInfo } from "./files.js";

export type ResourceOrderField = "created_at" | "updated_at" | "name" | "kind";

export type AttributeValueType = "TEXT" | "NUMBER";

export type AttributeScalar = string | number | boolean | null;

export type AttributesInFilter = Record<string, readonly AttributeScalar[]>;

export interface Resource<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> {
  revision: number;
  id: string;
  kind: string;
  name: string | null;
  alias: string | null;
  tenantId: string | null;
  ownerId: string | null;
  profileId?: string | null | undefined;
  profileVersionId?: string | null | undefined;
  objectGroupIds: string[];
  attributes: TAttrs;
  deletedAt: string | null;
  deletedBy: string | null;
  createdAt: string;
  updatedAt: string | null;
  managedBy: string | null;
  file?: FileInfo | null | undefined;
}

export interface ResourceList<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> {
  items: Resource<TAttrs>[];
  total: number;
}

export interface ListResourcesOptions {
  q?: string | undefined;
  kind?: string | undefined;
  tenantId?: string | null | undefined;
  attributesContains?: Record<string, unknown> | undefined;
  attributesIn?: AttributesInFilter | null | undefined;
  parentGroupId?: string | undefined;
  includeDescendants?: boolean | undefined;
  deleted?: DeletedFilter | undefined;
  order?: ResourceOrderField | undefined;
  orderAttribute?: string | undefined;
  orderAttributeType?: AttributeValueType | undefined;
  dir?: SortDir | undefined;
  limit?: number | undefined;
  offset?: number | undefined;
}

export interface ListCollectionOptions
  extends Omit<ListResourcesOptions, "kind"> {}

export interface CreateResourceInput<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> {
  id?: string | undefined;
  kind: string;
  name?: string | null | undefined;
  alias?: string | null | undefined;
  tenantId?: string | null | undefined;
  ownerId?: string | null | undefined;
  profileId?: string | null | undefined;
  profileVersionId?: string | null | undefined;
  attributes?: TAttrs | undefined;
}

export interface CreateCollectionItemInput<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> extends Omit<CreateResourceInput<TAttrs>, "kind"> {}

export interface UpdateResourceInput<
  TAttrs extends Record<string, unknown> = Record<string, unknown>,
> {
  name?: string | null | undefined;
  /**
   * Omit (`undefined`) to leave unchanged, or pass `null` to clear.
   */
  alias?: string | null | undefined;
  profileId?: string | null | undefined;
  profileVersionId?: string | null | undefined;
  attributes?: TAttrs | undefined;
}
