import { describe, expect, it, vi } from "vitest";
import {
  AtomClient,
  AtomError,
  type FetchLike,
  validateResourceAttributeQuery,
} from "../src/index.js";

function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

interface InvoiceAttrs extends Record<string, unknown> {
  status: string;
  amount: number;
}

describe("CollectionClient & ResourcesClient", () => {
  it("lists, creates, updates (preserving MaybeUndefined alias), and deletes typed collection items", async () => {
    const capturedCalls: Array<{
      query: string;
      variables: Record<string, unknown>;
    }> = [];
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables: Record<string, unknown>;
      };
      capturedCalls.push(body);

      if (body.query.includes("ListResources")) {
        return jsonResponse({
          data: {
            resources: {
              total: 1,
              items: [
                {
                  revision: 1,
                  id: "res-1",
                  kind: "invoice",
                  name: "INV-001",
                  alias: "inv-1",
                  tenantId: "tenant-1",
                  ownerId: "ent-1",
                  objectGroupIds: [],
                  attributes: { status: "open", amount: 150 },
                  deletedAt: null,
                  deletedBy: null,
                  createdAt: "2026-01-01T00:00:00Z",
                  updatedAt: null,
                  managedBy: null,
                },
              ],
            },
          },
        });
      }

      if (body.query.includes("CreateResource")) {
        return jsonResponse({
          data: {
            createResource: {
              revision: 1,
              id: "res-2",
              kind: "invoice",
              name: "INV-002",
              alias: null,
              tenantId: "tenant-1",
              ownerId: "ent-1",
              objectGroupIds: [],
              attributes: { status: "draft", amount: 50 },
              deletedAt: null,
              deletedBy: null,
              createdAt: "2026-01-01T00:00:00Z",
              updatedAt: null,
              managedBy: null,
            },
          },
        });
      }

      if (body.query.includes("UpdateResource")) {
        return jsonResponse({
          data: {
            updateResource: {
              revision: 2,
              id: "res-2",
              kind: "invoice",
              name: "INV-002",
              alias: null,
              tenantId: "tenant-1",
              ownerId: "ent-1",
              objectGroupIds: [],
              attributes: { status: "paid", amount: 50 },
              deletedAt: null,
              deletedBy: null,
              createdAt: "2026-01-01T00:00:00Z",
              updatedAt: "2026-01-02T00:00:00Z",
              managedBy: null,
            },
          },
        });
      }

      if (body.query.includes("DeleteResource")) {
        return jsonResponse({ data: { deleteResource: true } });
      }

      throw new Error(`Unexpected query: ${body.query}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      activeTenantId: "tenant-1",
      fetch: fetchMock,
    });

    const invoices = client.collection<InvoiceAttrs>("invoice");

    const list = await invoices.list({
      attributesIn: { status: ["open", "overdue"] },
      orderAttribute: "amount",
      orderAttributeType: "NUMBER",
      dir: "desc",
    });
    expect(list.items[0]?.attributes.amount).toBe(150);
    expect(capturedCalls[0]?.variables).toEqual({
      kind: "invoice",
      tenantId: "tenant-1",
      attributesIn: { status: ["open", "overdue"] },
      orderAttribute: "amount",
      orderAttributeType: "NUMBER",
      dir: "desc",
    });

    // Empty attributesIn {} is treated as valid no-op (omitted from GraphQL variables).
    await invoices.list({ attributesIn: {} });
    expect(capturedCalls[1]?.variables).toEqual({
      kind: "invoice",
      tenantId: "tenant-1",
    });

    await invoices.create({
      name: "INV-002",
      attributes: { status: "draft", amount: 50 },
    });
    expect(capturedCalls[2]?.variables.input).toEqual({
      kind: "invoice",
      name: "INV-002",
      tenantId: "tenant-1",
      attributes: { status: "draft", amount: 50 },
    });
    expect(
      Object.hasOwn(
        capturedCalls[2]?.variables.input as Record<string, unknown>,
        "profileId",
      ),
    ).toBe(false);

    // Update with alias: undefined omits alias; alias: null sends explicit null.
    await invoices.update("res-2", {
      attributes: { status: "paid", amount: 50 },
    });
    expect(
      Object.hasOwn(
        capturedCalls[3]?.variables.input as Record<string, unknown>,
        "alias",
      ),
    ).toBe(false);

    await invoices.update("res-2", {
      alias: null,
      profileId: "prof-2",
      profileVersionId: "ver-2",
    });
    expect(capturedCalls[4]?.variables.input).toEqual({
      alias: null,
      profileId: "prof-2",
      profileVersionId: "ver-2",
    });

    expect(await invoices.delete("res-2")).toBe(true);
  });

  it("enforces exact ResourceAttributeQuery validation rules client-side", () => {
    expect(() =>
      validateResourceAttributeQuery({ orderAttributeType: "NUMBER" }),
    ).toThrow(AtomError);

    for (const badKey of ["", "1a", "a-b", "a.b", "é", "a".repeat(65)]) {
      expect(() =>
        validateResourceAttributeQuery({ orderAttribute: badKey }),
      ).toThrow(AtomError);
      expect(() =>
        validateResourceAttributeQuery({
          attributesIn: { [badKey]: ["ok"] },
        }),
      ).toThrow(AtomError);
    }

    // Empty array rejected
    expect(() =>
      validateResourceAttributeQuery({ attributesIn: { status: [] } }),
    ).toThrow(AtomError);

    // Nested objects/arrays and non-finite numbers rejected
    expect(() =>
      validateResourceAttributeQuery({
        attributesIn: { status: [{ nested: true } as unknown as string] },
      }),
    ).toThrow(AtomError);
    expect(() =>
      validateResourceAttributeQuery({
        attributesIn: { count: [Number.NaN] },
      }),
    ).toThrow(AtomError);

    // String > 256 Unicode chars rejected
    expect(() =>
      validateResourceAttributeQuery({
        attributesIn: { tag: ["a".repeat(257)] },
      }),
    ).toThrow(AtomError);

    // > 20 keys rejected
    const tooManyKeys: Record<string, string[]> = {};
    for (let i = 0; i < 21; i += 1) {
      tooManyKeys[`k_${i}`] = ["v"];
    }
    expect(() =>
      validateResourceAttributeQuery({ attributesIn: tooManyKeys }),
    ).toThrow(AtomError);

    // > 200 total values rejected
    const tooManyValues: Record<string, number[]> = {
      k_1: Array.from({ length: 101 }, (_, idx) => idx),
      k_2: Array.from({ length: 100 }, (_, idx) => idx),
    };
    expect(() =>
      validateResourceAttributeQuery({ attributesIn: tooManyValues }),
    ).toThrow(AtomError);

    // Valid empty {} returns undefined (inert)
    expect(
      validateResourceAttributeQuery({ attributesIn: {} }),
    ).toBeUndefined();

    // Runtime null orderAttribute with orderAttributeType and non-string orderAttribute must reject
    expect(() =>
      validateResourceAttributeQuery({
        orderAttribute: null as unknown as string,
        orderAttributeType: "NUMBER",
      }),
    ).toThrow(AtomError);
    expect(() =>
      validateResourceAttributeQuery({
        orderAttribute: 123 as unknown as string,
      }),
    ).toThrow(AtomError);
  });

  it("allows explicit null profileId and profileVersionId to override collection defaults", async () => {
    const capturedInputs: Array<Record<string, unknown>> = [];
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        variables: { input: Record<string, unknown> };
      };
      capturedInputs.push(body.variables.input);
      return jsonResponse({
        data: {
          createResource: {
            revision: 1,
            id: "res-1",
            kind: "invoice",
            name: "INV",
            alias: null,
            tenantId: "tenant-1",
            ownerId: null,
            objectGroupIds: [],
            attributes: {},
            deletedAt: null,
            deletedBy: null,
            createdAt: "2026-01-01T00:00:00Z",
            updatedAt: null,
            managedBy: null,
          },
        },
      });
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      fetch: fetchMock,
    });
    const invoices = client.collection("invoice", {
      tenantId: "tenant-1",
      profileId: "default-prof",
      profileVersionId: "default-ver",
    });

    await invoices.create({ name: "Uses defaults" });
    await invoices.create({
      name: "Overrides defaults",
      profileId: null,
      profileVersionId: null,
    });

    expect(capturedInputs[0]?.profileId).toBe("default-prof");
    expect(capturedInputs[0]?.profileVersionId).toBe("default-ver");
    expect(capturedInputs[1]?.profileId).toBeNull();
    expect(capturedInputs[1]?.profileVersionId).toBeNull();
  });
});
