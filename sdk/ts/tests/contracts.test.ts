import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import yaml from "js-yaml";
import { describe, expect, it } from "vitest";
import {
  ATOM_PUBLIC_ERROR_CODES,
  RESOURCE_FIELDS,
  RETRYABLE_PUBLIC_ERROR_CODES,
} from "../src/index.js";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");

function readRepoFile(relPath: string): string {
  return readFileSync(resolve(REPO_ROOT, relPath), "utf8");
}

function extractGraphqlBlock(sdl: string, headerPrefix: string): string {
  const start = sdl.indexOf(headerPrefix);
  if (start === -1) {
    throw new Error(`Could not find SDL block: ${headerPrefix}`);
  }
  const braceStart = sdl.indexOf("{", start);
  const braceEnd = sdl.indexOf("\n}", braceStart);
  if (braceStart === -1 || braceEnd === -1) {
    throw new Error(`Malformed SDL block: ${headerPrefix}`);
  }
  return sdl.slice(braceStart + 1, braceEnd);
}

function extractFieldNames(blockBody: string): Set<string> {
  const names = new Set<string>();
  let inDocstring = false;
  for (const rawLine of blockBody.split("\n")) {
    const line = rawLine.trim();
    if (line === '"""') {
      inDocstring = !inDocstring;
      continue;
    }
    if (inDocstring || line.length === 0 || line.startsWith("#")) {
      continue;
    }
    const match = /^([A-Za-z_][A-Za-z0-9_]*)\s*(?:\(|:)/.exec(line);
    if (match?.[1]) {
      names.add(match[1]);
    }
  }
  return names;
}

describe("Repository v1 contract fidelity", () => {
  it("matches api/v1/graphql-error-contract.md error codes and retryable flags", () => {
    const doc = readRepoFile("api/v1/graphql-error-contract.md");
    const rowRegex = /^\|\s*`([A-Z_]+)`\s*\|\s*[^|]+\|\s*(Yes|No)\s*\|$/gm;

    const docCodes: string[] = [];
    const docRetryable: string[] = [];
    for (const match of doc.matchAll(rowRegex)) {
      const code = match[1];
      const retryable = match[2];
      if (code) {
        docCodes.push(code);
        if (retryable === "Yes") {
          docRetryable.push(code);
        }
      }
    }

    expect(docCodes).toEqual([...ATOM_PUBLIC_ERROR_CODES]);
    expect(docRetryable).toEqual([...RETRYABLE_PUBLIC_ERROR_CODES]);
  });

  it("matches apidocs/graphql-schema.graphql for all SDK operations and selected fields", () => {
    const sdl = readRepoFile("apidocs/graphql-schema.graphql");

    const queryFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type QueryRoot "),
    );
    const mutationFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type MutationRoot "),
    );
    const resourceFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type Resource "),
    );
    const fileInfoFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type FileInfo "),
    );
    const tenantFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type Tenant "),
    );
    const tenantRoleFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type TenantRoleAssignment "),
    );
    const loginResponseFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type LoginResponse "),
    );
    const tokenPairFields = extractFieldNames(
      extractGraphqlBlock(sdl, "type TokenPairResponse "),
    );
    const createResourceInputFields = extractFieldNames(
      extractGraphqlBlock(sdl, "input CreateResourceInput "),
    );
    const updateResourceInputFields = extractFieldNames(
      extractGraphqlBlock(sdl, "input UpdateResourceInput "),
    );
    const objectChangeInputFields = extractFieldNames(
      extractGraphqlBlock(sdl, "input ObjectChangeInput "),
    );

    for (const op of [
      "resources",
      "resource",
      "tenants",
      "myTenantRoles",
      "validateObjectLease",
    ]) {
      expect(queryFields.has(op)).toBe(true);
    }

    for (const op of [
      "login",
      "signup",
      "refreshToken",
      "createResource",
      "updateResource",
      "deleteResource",
      "commitObjectChanges",
      "acquireObjectLease",
      "renewObjectLease",
      "releaseObjectLease",
    ]) {
      expect(mutationFields.has(op)).toBe(true);
    }

    const selectedResourceFields = RESOURCE_FIELDS.trim()
      .split(/\s+/)
      .filter(Boolean);
    expect(selectedResourceFields).toContain("profileId");
    expect(selectedResourceFields).toContain("profileVersionId");
    expect(selectedResourceFields).toContain("ownerId");
    for (const field of selectedResourceFields) {
      expect(resourceFields.has(field)).toBe(true);
    }

    for (const field of [
      "sizeBytes",
      "contentType",
      "sha256",
      "public",
      "url",
      "updatedAt",
    ]) {
      expect(fileInfoFields.has(field)).toBe(true);
    }

    for (const field of [
      "id",
      "name",
      "alias",
      "status",
      "tags",
      "attributes",
      "createdBy",
      "updatedBy",
      "deletedAt",
      "deletedBy",
      "createdAt",
      "updatedAt",
      "managedBy",
    ]) {
      expect(tenantFields.has(field)).toBe(true);
    }

    for (const field of ["roleId", "roleName", "actions", "assignmentPaths"]) {
      expect(tenantRoleFields.has(field)).toBe(true);
    }

    for (const field of [
      "token",
      "entityId",
      "sessionId",
      "expiresAt",
      "emailVerified",
      "verificationRequired",
      "accessToken",
      "accessTokenExpiresAt",
      "refreshToken",
      "refreshTokenExpiresAt",
    ]) {
      expect(loginResponseFields.has(field)).toBe(true);
    }

    for (const field of [
      "token",
      "accessToken",
      "refreshToken",
      "accessTokenExpiresAt",
      "refreshTokenExpiresAt",
      "entityId",
      "sessionId",
    ]) {
      expect(tokenPairFields.has(field)).toBe(true);
    }

    for (const field of [
      "id",
      "kind",
      "profileId",
      "profileVersionId",
      "name",
      "alias",
      "tenantId",
      "ownerId",
      "attributes",
    ]) {
      expect(createResourceInputFields.has(field)).toBe(true);
    }

    for (const field of [
      "name",
      "alias",
      "profileId",
      "profileVersionId",
      "attributes",
    ]) {
      expect(updateResourceInputFields.has(field)).toBe(true);
    }

    for (const field of [
      "objectKind",
      "operation",
      "id",
      "tenantId",
      "kind",
      "profileId",
      "profileVersionId",
      "ownerId",
      "name",
      "alias",
      "attributes",
      "expectedRevision",
    ]) {
      expect(objectChangeInputFields.has(field)).toBe(true);
    }
  });

  it("matches apidocs/openapi.yaml for all SDK REST routes, params, and schemas", () => {
    const spec = yaml.load(readRepoFile("apidocs/openapi.yaml")) as {
      paths: Record<
        string,
        Record<string, { parameters?: Array<{ name: string; in: string }> }>
      >;
      components: {
        schemas: Record<
          string,
          { properties?: Record<string, unknown>; required?: string[] }
        >;
      };
    };

    const expectedRoutes: Array<[string, string[]]> = [
      ["/auth/public-config", ["get"]],
      ["/auth/signup", ["post"]],
      ["/auth/login", ["post"]],
      ["/auth/oauth/{provider}/start", ["get"]],
      ["/auth/oauth/exchange", ["post"]],
      ["/auth/oauth/verification", ["post"]],
      ["/auth/logout", ["post"]],
      ["/auth/introspect", ["get"]],
      ["/auth/session", ["get"]],
      ["/auth/sessions/{id}", ["get"]],
      ["/files", ["post"]],
      ["/files/{id}", ["get", "put", "delete"]],
      ["/files/{id}/signed-url", ["post"]],
      ["/graphql", ["post"]],
    ];

    for (const [path, methods] of expectedRoutes) {
      const pathItem = spec.paths[path];
      expect(pathItem, `missing OpenAPI path ${path}`).toBeDefined();
      for (const method of methods) {
        expect(
          pathItem?.[method],
          `missing OpenAPI method ${method.toUpperCase()} ${path}`,
        ).toBeDefined();
      }
    }

    const uploadParams = new Set(
      (spec.paths["/files"]?.post?.parameters ?? []).map((p) => p.name),
    );
    for (const param of ["tenant_id", "name", "alias", "owner_id", "public"]) {
      expect(uploadParams.has(param)).toBe(true);
    }

    const oauthStartParams = new Set(
      (spec.paths["/auth/oauth/{provider}/start"]?.get?.parameters ?? []).map(
        (p) => p.name,
      ),
    );
    expect(oauthStartParams.has("return_to")).toBe(true);
    expect(oauthStartParams.has("client_state")).toBe(true);

    const fileSchemaProps = Object.keys(
      spec.components.schemas.File?.properties ?? {},
    );
    for (const field of [
      "id",
      "tenant_id",
      "owner_id",
      "name",
      "alias",
      "size_bytes",
      "content_type",
      "sha256",
      "public",
      "url",
      "created_at",
      "updated_at",
    ]) {
      expect(fileSchemaProps).toContain(field);
    }

    const gqlErrorCodes = (
      spec.components.schemas.GraphQLErrorExtensions?.properties?.code as {
        enum?: string[];
      }
    )?.enum;
    expect(gqlErrorCodes).toEqual([...ATOM_PUBLIC_ERROR_CODES]);
  });
});
