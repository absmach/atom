import type { LucideIcon } from "lucide-react";
import {
  Boxes,
  Braces,
  Building2,
  FileKey,
  Fingerprint,
  Landmark,
  ScrollText,
} from "lucide-react";

export type CrudAction = "create" | "read" | "update" | "delete";

export type CrudFilter = {
  key: string;
  variable?: string;
  label: string;
  allLabel?: string;
  type: "text" | "select";
  placeholder?: string;
  options?: Array<{ label: string; value: string }>;
  optionsQuery?: string;
  optionsQueryName?: string;
  optionValueKey?: string;
  optionLabelKey?: string;
  scopeOptionsByTenant?: boolean;
};

export type CrudSortOption = {
  label: string;
  value: string;
};

export type CrudResource = {
  key: string;
  title: string;
  route: string;
  description: string;
  icon: LucideIcon;
  queryName: string;
  listQuery?: string;
  createMutation?: string;
  deleteMutation?: string;
  /**
   * Reverses a soft delete while the row is still within the purge retention
   * window. Only set for soft-deletable resources; the Restore action surfaces
   * exclusively on tombstoned rows (see `CrudTable`).
   */
  restoreMutation?: string;
  /**
   * Physically purges a soft-deleted row, bypassing the retention window.
   * Irreversible. Like restore, the action surfaces exclusively on tombstoned
   * rows (see `CrudTable`).
   */
  purgeMutation?: string;
  deleteIdField?: string;
  formAttributes?: boolean;
  tenantFilter?: boolean;
  /**
   * When set, the Create button routes here instead of opening the generic
   * single-mutation create sheet. Use for resources whose Create is a
   * dedicated multi-step flow (e.g. PKI authority provisioning).
   */
  createHref?: string;
  filters?: CrudFilter[];
  /**
   * Status values always offered in the status dropdown, independent of the
   * rows on the current page. Keeps the filter stable across applied filters.
   */
  statusOptions?: string[];
  sortOptions?: CrudSortOption[];
  columns: Array<{
    key: string;
    label: string;
    priority?: "high" | "medium" | "low";
  }>;
  sampleRows: Array<Record<string, unknown>>;
  missing: Partial<Record<CrudAction, string>>;
};

const commonSortOptions: CrudSortOption[] = [
  { label: "Created", value: "created_at" },
  { label: "Updated", value: "updated_at" },
  { label: "Name", value: "name" },
];

const lifecycleFilter: CrudFilter = {
  key: "deleted",
  variable: "deleted",
  label: "Lifecycle",
  allLabel: "Live",
  type: "select",
  options: [{ label: "Deleted", value: "deleted" }],
};

const tenantSelectFilter: CrudFilter = {
  key: "tenantId",
  variable: "tenantId",
  label: "Tenant",
  allLabel: "All Tenants",
  type: "select",
  optionsQuery: `query CrudTenantFilterTenants { tenants(limit: 200, offset: 0) { items { id name alias } } }`,
  optionsQueryName: "tenants",
  optionValueKey: "id",
  optionLabelKey: "name",
};

export const crudResources: CrudResource[] = [
  {
    key: "tenants",
    title: "Tenants",
    route: "/tenants",
    description:
      "Top-level boundaries for entities, resources, groups, roles, and assignments.",
    icon: Building2,
    queryName: "tenants",
    listQuery: `query Tenants($q: String, $deleted: DeletedFilter, $order: TenantOrderField, $dir: SortDir, $limit: Int = 50, $offset: Int = 0) { tenants(q: $q, deleted: $deleted, order: $order, dir: $dir, limit: $limit, offset: $offset) { total items { id name alias tags attributes status deletedAt deletedBy createdAt updatedAt managedBy } } }`,
    createMutation: `mutation CreateTenant($input: CreateTenantInput!) { createTenant(input: $input) { id name alias tags status createdAt updatedAt } }`,
    deleteMutation: `mutation DeleteTenant($id: ID!) { deleteTenant(id: $id) }`,
    restoreMutation: `mutation RestoreTenant($id: ID!) { restoreTenant(id: $id) { id } }`,
    purgeMutation: `mutation PurgeTenant($id: ID!) { purgeTenant(id: $id) }`,
    deleteIdField: "id",
    formAttributes: true,
    filters: [lifecycleFilter],
    sortOptions: [
      ...commonSortOptions,
      { label: "Alias", value: "alias" },
      { label: "Status", value: "status" },
    ],
    columns: [
      { key: "name", label: "Name", priority: "high" },
      { key: "alias", label: "Alias", priority: "medium" },
      { key: "tags", label: "Tags", priority: "medium" },
      { key: "status", label: "Status", priority: "high" },
      { key: "managedBy", label: "Managed", priority: "medium" },
      { key: "deletedAt", label: "Deleted at", priority: "low" },
      { key: "deletedBy", label: "Deleted by", priority: "low" },
      { key: "createdAt", label: "Created", priority: "low" },
      { key: "updatedAt", label: "Updated", priority: "low" },
    ],
    sampleRows: [
      { id: "global", name: "Global", alias: "-", status: "active" },
    ],
    missing: {},
  },
  {
    key: "entities",
    title: "Entities",
    route: "/entities",
    description:
      "Humans, devices, services, workloads, and applications managed as first-class principals.",
    icon: Fingerprint,
    queryName: "entities",
    tenantFilter: true,
    listQuery: `query Entities($q: String, $tenantId: ID, $kind: EntityKind, $status: EntityStatus, $deleted: DeletedFilter, $order: EntityOrderField, $dir: SortDir, $limit: Int = 50, $offset: Int = 0) { entities(q: $q, tenantId: $tenantId, kind: $kind, status: $status, deleted: $deleted, order: $order, dir: $dir, limit: $limit, offset: $offset) { total items { id kind profileId profileVersionId name alias externalId tenantId parentGroupId objectGroupIds attributes status deletedAt deletedBy createdAt updatedAt managedBy } } }`,
    createMutation: `mutation CreateEntity($input: CreateEntityInput!) { createEntity(input: $input) { id kind profileId profileVersionId name alias externalId tenantId status createdAt updatedAt } }`,
    deleteMutation: `mutation DeleteEntity($id: ID!) { deleteEntity(id: $id) }`,
    restoreMutation: `mutation RestoreEntity($id: ID!) { restoreEntity(id: $id) }`,
    purgeMutation: `mutation PurgeEntity($id: ID!) { purgeEntity(id: $id) }`,
    deleteIdField: "id",
    formAttributes: true,
    // `suspended` exists in the schema but no entity mutation ever sets it
    // (Disable → inactive, Enable → active), so offering it would always return
    // zero rows. Surface only the reachable states.
    statusOptions: ["active", "inactive"],
    sortOptions: [
      ...commonSortOptions,
      { label: "Kind", value: "kind" },
      { label: "Status", value: "status" },
    ],
    filters: [
      lifecycleFilter,
      {
        key: "kind",
        variable: "kind",
        label: "Kind",
        type: "select",
        options: [
          { label: "Human", value: "human" },
          { label: "Device", value: "device" },
          { label: "Service", value: "service" },
          { label: "Workload", value: "workload" },
          { label: "Application", value: "application" },
        ],
      },
      tenantSelectFilter,
    ],
    columns: [
      { key: "name", label: "Name", priority: "high" },
      { key: "alias", label: "Alias", priority: "medium" },
      { key: "externalId", label: "External ID", priority: "medium" },
      { key: "kind", label: "Kind", priority: "high" },
      { key: "profileId", label: "Profile", priority: "medium" },
      { key: "status", label: "Status", priority: "high" },
      { key: "managedBy", label: "Managed", priority: "medium" },
      { key: "tenantId", label: "Tenant", priority: "medium" },
      { key: "deletedAt", label: "Deleted at", priority: "low" },
      { key: "deletedBy", label: "Deleted by", priority: "low" },
      { key: "createdAt", label: "Created", priority: "low" },
      { key: "updatedAt", label: "Updated", priority: "low" },
    ],
    sampleRows: [
      {
        id: "demo-entity",
        name: "sensor-gateway-01",
        externalId: "SN-001",
        kind: "device",
        status: "active",
        tenantId: "factory-a",
      },
    ],
    missing: {},
  },
  {
    key: "profiles",
    title: "Profiles",
    route: "/profiles",
    description:
      "Schema-backed platform modeling for entities and future object types.",
    icon: Braces,
    queryName: "profiles",
    tenantFilter: true,
    listQuery: `query Profiles($tenantId: ID, $limit: Int = 50, $offset: Int = 0) { profiles(tenantId: $tenantId, limit: $limit, offset: $offset) { total items { id objectKind kind key displayName tenantId status createdAt updatedAt } } }`,
    createMutation: `mutation CreateProfile($input: CreateProfileInput!) { createProfile(input: $input) { id objectKind kind key displayName status createdAt updatedAt } }`,
    columns: [
      { key: "displayName", label: "Display name", priority: "high" },
      { key: "objectKind", label: "Object", priority: "medium" },
      { key: "kind", label: "Kind", priority: "medium" },
      { key: "tenantId", label: "Scope", priority: "medium" },
      { key: "status", label: "Status", priority: "high" },
      { key: "createdAt", label: "Created", priority: "low" },
      { key: "updatedAt", label: "Updated", priority: "low" },
    ],
    sampleRows: [
      {
        id: "profile-user",
        displayName: "User",
        objectKind: "entity",
        kind: "human",
        status: "active",
      },
    ],
    missing: {},
  },
];

export const secondaryResources: CrudResource[] = [
  {
    key: "audit",
    title: "Audit Logs",
    route: "/audit",
    description: "Immutable identity and authorization activity.",
    icon: ScrollText,
    queryName: "auditLogs",
    columns: [
      { key: "event", label: "Event", priority: "high" },
      { key: "outcome", label: "Outcome", priority: "high" },
      { key: "createdAt", label: "Time", priority: "medium" },
    ],
    sampleRows: [
      {
        id: "audit-demo",
        event: "authz.check",
        outcome: "allow",
        createdAt: "recently",
      },
    ],
    missing: {
      create: "Audit logs are system-written.",
      update: "Audit logs are immutable.",
      delete: "Audit logs are immutable.",
    },
  },
  {
    key: "profile-versions",
    title: "Profile Versions",
    route: "/profiles",
    description:
      "JSON Schema and UI schema revisions for profile-driven forms.",
    icon: Boxes,
    queryName: "profileVersions",
    columns: [
      { key: "version", label: "Version", priority: "high" },
      { key: "status", label: "Status", priority: "high" },
      { key: "createdAt", label: "Created", priority: "medium" },
    ],
    sampleRows: [
      { id: "profile-v1", version: 1, status: "active", createdAt: "seeded" },
    ],
    missing: {
      update: "Profile version updates are not available yet.",
      delete: "Profile version deletion is not available yet.",
    },
  },
  {
    key: "pki-authorities",
    title: "PKI Authorities",
    route: "/pki/authorities",
    description:
      "Managed certificate authorities: root trust anchor, platform intermediate, platform leaf issuer, and per-tenant intermediates.",
    icon: Landmark,
    queryName: "pkiAuthorities",
    tenantFilter: true,
    createHref: "/pki/actions",
    listQuery: `query PkiAuthorities($tenantId: ID) { pkiAuthorities(tenantId: $tenantId) { id kind version status issuanceEnabled subject serialNumber tenantId ocspUrl caIssuersUrl crlDistributionPointUrl notBefore notAfter createdAt updatedAt } }`,
    columns: [
      { key: "kind", label: "Kind", priority: "high" },
      { key: "subject", label: "Subject", priority: "high" },
      { key: "status", label: "Status", priority: "high" },
      { key: "version", label: "Version", priority: "medium" },
      { key: "tenantId", label: "Tenant", priority: "medium" },
      { key: "notAfter", label: "Not after", priority: "medium" },
      { key: "createdAt", label: "Created", priority: "low" },
    ],
    sampleRows: [
      {
        id: "authority-demo",
        kind: "tenant_intermediate",
        subject: "CN=demo-tenant intermediate",
        status: "active",
        version: 1,
      },
    ],
    missing: {
      create:
        "Use PKI → Actions → Import Root / Provision Tenant CA. Authority provisioning is a multi-step flow that needs an offline signing ceremony.",
      update: "Authority updates are not available yet.",
      delete: "Use PKI → Actions → Retire Authority (2-step wizard).",
    },
  },
  {
    key: "pki-certificates",
    title: "PKI Certificates",
    route: "/pki/certificates",
    description:
      "Managed leaf certificates issued to entities across every tenant. Filter to inspect a single tenant, entity, or issuer. Delete revokes the certificate with reason `unspecified` — use the playground for a full reason code.",
    icon: FileKey,
    queryName: "certificates",
    tenantFilter: true,
    createHref: "/pki/actions",
    listQuery: `query PkiCertificates($tenantId: ID, $entityId: ID, $issuerId: ID, $status: String, $limit: Int = 50, $offset: Int = 0) { certificates(tenantId: $tenantId, entityId: $entityId, issuerId: $issuerId, status: $status, limit: $limit, offset: $offset) { total items { credentialId entityId issuerId serialNumber fingerprintSha256 status expiresAt createdAt } } }`,
    // The framework's Delete button maps here. `revokeCertificateV2` is a
    // safe stand-in: it is idempotent, immutable, and the only supported
    // "remove from active use" operation for a managed certificate.
    deleteMutation: `mutation RevokeCertificateFromList($id: ID!) { revokeCertificateV2(input: { credentialId: $id, reason: "unspecified" }) { certificate { status } } }`,
    deleteIdField: "credentialId",
    columns: [
      { key: "serialNumber", label: "Serial", priority: "high" },
      { key: "entityId", label: "Entity", priority: "high" },
      { key: "issuerId", label: "Issuer", priority: "medium" },
      { key: "status", label: "Status", priority: "high" },
      { key: "expiresAt", label: "Expires", priority: "medium" },
      { key: "fingerprintSha256", label: "Fingerprint", priority: "low" },
      { key: "createdAt", label: "Issued", priority: "low" },
    ],
    sampleRows: [
      {
        credentialId: "cert-demo",
        serialNumber: "01",
        entityId: "device-01",
        status: "active",
      },
    ],
    missing: {
      create:
        "Use PKI → Actions → Issue from CSR (upload a CSR) or Generate & Issue (browser-generated keypair).",
      update: "Certificate updates are not available yet.",
    },
  },
];

export function resourceByKey(key: string) {
  return [...crudResources, ...secondaryResources].find(
    (resource) => resource.key === key,
  );
}

export function requireResource(key: string) {
  const resource = resourceByKey(key);
  if (!resource) {
    throw new Error(`Unknown Atom admin resource: ${key}`);
  }
  return resource;
}
