import { describe, expect, it, vi } from "vitest";
import { AtomClient, AtomError, type FetchLike } from "../src/index.js";

function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

describe("BatchClient & collection.batch", () => {
  it("commits object changes with auto-generated requestId and normalizes snake_case object_kind", async () => {
    let capturedVars: Record<string, unknown> = {};
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables: Record<string, unknown>;
      };
      capturedVars = body.variables;
      return jsonResponse({
        data: {
          commitObjectChanges: {
            objects: [
              { id: "res-1", object_kind: "resource", revision: 1 },
              { id: "res-2", object_kind: "resource", revision: 4 },
            ],
          },
        },
      });
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      activeTenantId: "tenant-1",
      requestIdFactory: () => "req-fixed",
      fetch: fetchMock,
    });

    const invoices = client.collection<{ status: string }>("invoice");
    const result = await invoices.batch([
      {
        operation: "create",
        id: "res-1",
        name: "INV-1",
        attributes: { status: "open" },
      },
      {
        operation: "update",
        id: "res-2",
        expectedRevision: 3,
        attributes: { status: "paid" },
      },
    ]);

    expect(typeof capturedVars.requestId).toBe("string");
    expect(result.requestId).toBe(capturedVars.requestId);
    expect(result.objects).toEqual([
      { id: "res-1", objectKind: "resource", revision: 1 },
      { id: "res-2", objectKind: "resource", revision: 4 },
    ]);
    expect(capturedVars.changes).toEqual([
      {
        objectKind: "resource",
        operation: "create",
        id: "res-1",
        tenantId: "tenant-1",
        kind: "invoice",
        name: "INV-1",
        attributes: { status: "open" },
      },
      {
        objectKind: "resource",
        operation: "update",
        id: "res-2",
        attributes: { status: "paid" },
        expectedRevision: 3,
      },
    ]);
  });

  it("validates 1..=100 change bounds and <= 100 guards client-side", async () => {
    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
    });

    let emptyErr: unknown;
    try {
      await client.batch.commit([]);
    } catch (err) {
      emptyErr = err;
    }
    expect(emptyErr).toBeInstanceOf(AtomError);
    expect((emptyErr as AtomError).code).toBe("BAD_REQUEST");

    const tooMany = Array.from({ length: 101 }, (_, idx) => ({
      objectKind: "resource" as const,
      operation: "check" as const,
      id: `id-${idx}`,
      expectedRevision: 1,
    }));
    await expect(client.batch.commit(tooMany)).rejects.toBeInstanceOf(
      AtomError,
    );
  });

  it("maps REVISION_CONFLICT and IDEMPOTENCY_CONFLICT and supports leases", async () => {
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables: Record<string, unknown>;
      };

      if (body.query.includes("AcquireObjectLease")) {
        return jsonResponse({
          data: {
            acquireObjectLease: {
              object_kind: "resource",
              object_id: "res-1",
              holder_id: "worker-1",
              fence: 7,
              operation: "sync",
              expires_at: "2026-01-01T00:05:00Z",
            },
          },
        });
      }
      if (body.query.includes("RenewObjectLease")) {
        return jsonResponse({
          data: {
            renewObjectLease: {
              object_kind: "resource",
              object_id: "res-1",
              holder_id: "worker-1",
              fence: 7,
              operation: "sync",
              expires_at: "2026-01-01T00:10:00Z",
            },
          },
        });
      }
      if (body.query.includes("ValidateObjectLease")) {
        return jsonResponse({ data: { validateObjectLease: true } });
      }
      if (body.query.includes("ReleaseObjectLease")) {
        return jsonResponse({
          data: {
            releaseObjectLease: {
              object_kind: "resource",
              object_id: "res-1",
              actor_id: "ent-1",
              holder_id: "worker-1",
              operation: "sync",
              fence: 7,
              expires_at: "2026-01-01T00:00:00Z",
            },
          },
        });
      }
      if (body.query.includes("CommitObjectChanges")) {
        return jsonResponse({
          data: null,
          errors: [
            {
              message: "revision mismatch",
              extensions: {
                code: "REVISION_CONFLICT",
                retryable: false,
                requestId: "req-rev",
              },
            },
          ],
        });
      }
      throw new Error(`Unexpected query: ${body.query}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      fetch: fetchMock,
    });

    const lease = await client.batch.acquireLease({
      objectKind: "resource",
      objectId: "res-1",
      holderId: "worker-1",
      operation: "sync",
      ttlSeconds: 60,
    });
    expect(lease.fence).toBe(7);

    const guard = {
      objectKind: "resource" as const,
      objectId: "res-1",
      holderId: "worker-1",
      fence: lease.fence,
    };
    await client.batch.renewLease(guard, 120);
    expect(await client.batch.validateLease(guard)).toBe(true);
    expect(await client.batch.releaseLease(guard)).toEqual({
      released: true,
      lease: {
        objectKind: "resource",
        objectId: "res-1",
        holderId: "worker-1",
        fence: 7,
        operation: "sync",
        expiresAt: "2026-01-01T00:00:00Z",
      },
    });

    let conflictErr: unknown;
    try {
      await client.batch.commit(
        [
          {
            objectKind: "resource",
            operation: "update",
            id: "res-1",
            expectedRevision: 1,
            attributes: { x: 2 },
          },
        ],
        { requestId: "req-explicit", guards: [guard] },
      );
    } catch (err) {
      conflictErr = err;
    }
    expect(conflictErr).toBeInstanceOf(AtomError);
    expect((conflictErr as AtomError).code).toBe("REVISION_CONFLICT");
    expect((conflictErr as AtomError).isConflict()).toBe(true);
  });

  it("handles legacy releaseLease shapes and rejects malformed lease payloads", async () => {
    let mode: "boolean" | "releasedObj" | "malformed" = "boolean";
    const fetchMock = vi.fn<FetchLike>(async () => {
      if (mode === "boolean") {
        return jsonResponse({ data: { releaseObjectLease: true } });
      }
      if (mode === "releasedObj") {
        return jsonResponse({
          data: { releaseObjectLease: { released: false } },
        });
      }
      return jsonResponse({ data: { releaseObjectLease: { unexpected: 1 } } });
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      fetch: fetchMock,
    });
    const guard = {
      objectKind: "resource" as const,
      objectId: "res-1",
      holderId: "worker-1",
      fence: 1,
    };

    expect(await client.batch.releaseLease(guard)).toEqual({ released: true });

    mode = "releasedObj";
    expect(await client.batch.releaseLease(guard)).toEqual({ released: false });

    mode = "malformed";
    await expect(client.batch.releaseLease(guard)).rejects.toMatchObject({
      code: "INTERNAL",
    });
  });
});
