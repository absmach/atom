import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { describe, expect, it, vi } from "vitest";
import {
  AtomClient,
  AtomError,
  type FetchLike,
  MemoryTokenStore,
} from "../src/index.js";

describe("FilesClient", () => {
  it("uploads, replaces, fetches GraphQL metadata, creates signed URL, downloads (200/206/304/signed), and deletes", async () => {
    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = new URL(String(input));
      const method = init?.method ?? "GET";
      const headers = new Headers(init?.headers);

      if (method === "POST" && url.pathname === "/files") {
        expect(url.searchParams.get("tenant_id")).toBe("tenant-1");
        expect(url.searchParams.get("name")).toBe("avatar.png");
        expect(url.searchParams.get("public")).toBe("true");
        expect(headers.get("content-type")).toBe("image/png");
        expect(headers.get("authorization")).toBe("Bearer jwt");
        return new Response(
          JSON.stringify({
            id: "file-1",
            tenant_id: "tenant-1",
            owner_id: "ent-1",
            name: "avatar.png",
            alias: "avatar",
            size_bytes: 4,
            content_type: "image/png",
            sha256: "abc123",
            public: true,
            url: "https://atom.example.test/files/file-1",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z",
          }),
          { status: 201, headers: { "content-type": "application/json" } },
        );
      }

      if (method === "PUT" && url.pathname === "/files/file-1") {
        expect(headers.get("content-type")).toBe("image/webp");
        return new Response(
          JSON.stringify({
            id: "file-1",
            tenant_id: "tenant-1",
            owner_id: "ent-1",
            name: "avatar.png",
            alias: "avatar",
            size_bytes: 5,
            content_type: "image/webp",
            sha256: "def456",
            public: true,
            url: "https://atom.example.test/files/file-1",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-02T00:00:00Z",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }

      if (method === "POST" && url.pathname === "/graphql") {
        const body = JSON.parse(String(init?.body)) as { query: string };
        expect(body.query).toContain("GetFileMetadata");
        return new Response(
          JSON.stringify({
            data: {
              resource: {
                revision: 2,
                id: "file-1",
                kind: "file",
                name: "avatar.png",
                alias: "avatar",
                tenantId: "tenant-1",
                ownerId: "ent-1",
                objectGroupIds: [],
                attributes: {},
                deletedAt: null,
                deletedBy: null,
                createdAt: "2026-01-01T00:00:00Z",
                updatedAt: "2026-01-02T00:00:00Z",
                managedBy: null,
                file: {
                  sizeBytes: 5,
                  contentType: "image/webp",
                  sha256: "def456",
                  public: true,
                  url: "https://atom.example.test/files/file-1",
                  updatedAt: "2026-01-02T00:00:00Z",
                },
              },
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }

      if (method === "POST" && url.pathname === "/files/file-1/signed-url") {
        expect(JSON.parse(String(init?.body))).toEqual({ expires_in: 300 });
        return new Response(
          JSON.stringify({
            url: "https://atom.example.test/files/file-1?expires=9999&signature=sig",
            expires_at: "2026-01-02T00:05:00Z",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }

      if (method === "GET" && url.pathname === "/files/file-1") {
        if (url.searchParams.get("signature") === "sig") {
          // Signed URL downloads must omit Authorization header.
          expect(headers.get("authorization")).toBeNull();
          return new Response(new Uint8Array([1, 2, 3, 4, 5]), {
            status: 200,
            headers: {
              "content-type": "image/webp",
              "content-length": "5",
              etag: '"def456"',
            },
          });
        }
        if (headers.get("if-none-match") === '"def456"') {
          return new Response(null, {
            status: 304,
            headers: { etag: '"def456"' },
          });
        }
        if (headers.get("range") === "bytes=0-1") {
          return new Response(new Uint8Array([1, 2]), {
            status: 206,
            headers: {
              "content-type": "image/webp",
              "content-range": "bytes 0-1/5",
              "content-length": "2",
              etag: '"def456"',
            },
          });
        }
      }

      if (method === "DELETE" && url.pathname === "/files/file-1") {
        return new Response(null, { status: 204 });
      }

      throw new Error(`Unexpected request: ${method} ${url.toString()}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      activeTenantId: "tenant-1",
      fetch: fetchMock,
    });

    const uploaded = await client.files.upload(new Uint8Array([1, 2, 3, 4]), {
      name: "avatar.png",
      public: true,
      contentType: "image/png",
    });
    expect(uploaded.sizeBytes).toBe(4);
    expect(uploaded.sha256).toBe("abc123");

    const replaced = await client.files.replace(
      "file-1",
      new Uint8Array([1, 2, 3, 4, 5]),
      { contentType: "image/webp" },
    );
    expect(replaced.sizeBytes).toBe(5);

    const meta = await client.files.getMetadata("file-1");
    expect(meta.file?.sha256).toBe("def456");

    await expect(
      client.files.createSignedUrl("file-1", 0),
    ).rejects.toBeInstanceOf(AtomError);
    const signed = await client.files.createSignedUrl("file-1", 300);
    expect(signed.expiresAt).toBe("2026-01-02T00:05:00Z");

    const signedDownload = await client.files.download("file-1", {
      expires: 9999,
      signature: "sig",
    });
    expect(signedDownload.status).toBe(200);
    expect(await signedDownload.bytes()).toEqual(
      new Uint8Array([1, 2, 3, 4, 5]),
    );

    const partial = await client.files.download("file-1", {
      range: "bytes=0-1",
    });
    expect(partial.status).toBe(206);
    expect(partial.contentRange).toBe("bytes 0-1/5");
    expect(await partial.bytes()).toEqual(new Uint8Array([1, 2]));

    const notModified = await client.files.download("file-1", {
      ifNoneMatch: '"def456"',
    });
    expect(notModified.status).toBe(304);
    expect(notModified.notModified).toBe(true);

    await client.files.delete("file-1");
  });

  it("sets duplex: half for ReadableStream upload and replace bodies", async () => {
    const observedDuplex: Array<{ method: string; duplex: unknown }> = [];

    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = new URL(String(input));
      const method = init?.method ?? "GET";
      const maybeDuplex = (init as RequestInit & { duplex?: unknown })?.duplex;
      observedDuplex.push({ method, duplex: maybeDuplex });

      if (method === "POST" && url.pathname === "/files") {
        return new Response(
          JSON.stringify({
            id: "file-stream",
            tenant_id: null,
            owner_id: null,
            name: "stream.bin",
            alias: null,
            size_bytes: 5,
            content_type: "application/octet-stream",
            sha256: "stream-sha",
            public: false,
            url: "https://atom.example.test/files/file-stream",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z",
          }),
          { status: 201, headers: { "content-type": "application/json" } },
        );
      }

      if (method === "PUT" && url.pathname === "/files/file-stream") {
        return new Response(
          JSON.stringify({
            id: "file-stream",
            tenant_id: null,
            owner_id: null,
            name: "stream.bin",
            alias: null,
            size_bytes: 7,
            content_type: "application/octet-stream",
            sha256: "stream-sha-2",
            public: false,
            url: "https://atom.example.test/files/file-stream",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:01Z",
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }

      throw new Error(`Unexpected request: ${method} ${url.toString()}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      fetch: fetchMock,
    });

    const makeStream = (bytes: Uint8Array) =>
      new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(bytes);
          controller.close();
        },
      });

    await client.files.upload(makeStream(new Uint8Array([1, 2, 3, 4, 5])), {
      name: "stream.bin",
    });
    await client.files.replace(
      "file-stream",
      makeStream(new Uint8Array([6, 7, 8, 9, 10, 11, 12])),
    );

    expect(observedDuplex).toEqual([
      { method: "POST", duplex: "half" },
      { method: "PUT", duplex: "half" },
    ]);
  });

  it("uploads and replaces a ReadableStream with native Node fetch against a real HTTP server", async () => {
    const receivedBodies: Array<{ method: string; bytes: Uint8Array }> = [];
    const server = createServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on("data", (chunk: Buffer) => chunks.push(chunk));
      req.on("end", () => {
        const payload = Buffer.concat(chunks);
        receivedBodies.push({
          method: req.method ?? "GET",
          bytes: new Uint8Array(payload),
        });
        res.statusCode = req.method === "POST" ? 201 : 200;
        res.setHeader("content-type", "application/json");
        res.end(
          JSON.stringify({
            id: "file-live",
            tenant_id: null,
            owner_id: null,
            name: "live.bin",
            alias: null,
            size_bytes: payload.byteLength,
            content_type: "application/octet-stream",
            sha256: "live-sha",
            public: false,
            url: "http://127.0.0.1/files/file-live",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z",
          }),
        );
      });
    });

    await new Promise<void>((resolve) => {
      server.listen(0, "127.0.0.1", () => resolve());
    });

    try {
      const addr = server.address() as AddressInfo;
      const client = new AtomClient({
        baseUrl: `http://127.0.0.1:${addr.port}`,
        accessToken: "jwt",
      });

      const makeStream = (chunks: Uint8Array[]) =>
        new ReadableStream<Uint8Array>({
          start(controller) {
            for (const c of chunks) {
              controller.enqueue(c);
            }
            controller.close();
          },
        });

      const uploaded = await client.files.upload(
        makeStream([new Uint8Array([10, 20]), new Uint8Array([30, 40])]),
        { name: "live.bin" },
      );
      expect(uploaded.id).toBe("file-live");
      expect(uploaded.sizeBytes).toBe(4);

      const replaced = await client.files.replace(
        "file-live",
        makeStream([new Uint8Array([50, 60, 70])]),
      );
      expect(replaced.sizeBytes).toBe(3);

      expect(receivedBodies).toEqual([
        { method: "POST", bytes: new Uint8Array([10, 20, 30, 40]) },
        { method: "PUT", bytes: new Uint8Array([50, 60, 70]) },
      ]);
    } finally {
      await new Promise<void>((resolve, reject) => {
        server.close((err) => (err ? reject(err) : resolve()));
      });
    }
  });

  it("does not replay a consumed ReadableStream after 401 and returns an actionable AtomError", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const makeStream = (bytes: Uint8Array) =>
      new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(bytes);
          controller.close();
        },
      });

    for (const op of ["upload", "replace"] as const) {
      let uploadCalls = 0;
      let refreshCalls = 0;
      const fetchMock = vi.fn<FetchLike>(async (input, init) => {
        const url = new URL(String(input));
        if (url.pathname === "/graphql") {
          refreshCalls += 1;
          throw new Error(
            "RefreshToken should not be called for non-replayable stream",
          );
        }
        uploadCalls += 1;
        // Consume the body using Node's native Request just like fetch() does.
        const req = new Request(url, init);
        await req.arrayBuffer();
        return new Response(JSON.stringify({ error: "expired token" }), {
          status: 401,
          headers: { "content-type": "application/json" },
        });
      });

      const store = new MemoryTokenStore({
        accessToken: "stale-jwt",
        accessTokenExpiresAt: future,
        refreshToken: "atom_rt_1",
        refreshTokenExpiresAt: future,
        entityId: "ent-1",
        sessionId: "sess-1",
        tenantId: null,
      });

      const client = new AtomClient({
        baseUrl: "https://atom.example.test",
        tokenStore: store,
        fetch: fetchMock,
      });

      const stream = makeStream(new Uint8Array([1, 2, 3, 4]));
      let caught: unknown;
      try {
        if (op === "upload") {
          await client.files.upload(stream, { name: "stream.bin" });
        } else {
          await client.files.replace("file-1", stream);
        }
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(AtomError);
      const atomErr = caught as AtomError;
      expect(atomErr.code).toBe("UNAUTHENTICATED");
      expect(atomErr.status).toBe(401);
      expect(atomErr.retryable).toBe(false);
      expect(atomErr.message).toContain("ReadableStream");
      expect(atomErr.message).toContain("Uint8Array");
      expect(atomErr.message).toContain("body factory");
      expect(stream.locked).toBe(true);
      expect(uploadCalls).toBe(1);
      expect(refreshCalls).toBe(0);
    }
  });

  it("does not replay a consumed ReadableStream on transient 503 even when idempotent: true", async () => {
    let calls = 0;
    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      calls += 1;
      const req = new Request(String(input), init);
      await req.arrayBuffer();
      return new Response(JSON.stringify({ error: "busy" }), {
        status: 503,
        headers: { "content-type": "application/json" },
      });
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "jwt",
      retry: { maxRetries: 2, baseDelayMs: 1 },
      fetch: fetchMock,
    });

    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([9, 8, 7]));
        controller.close();
      },
    });

    await expect(
      client.transport.requestRestResponse("/files", {
        method: "POST",
        body: stream,
        idempotent: true,
      }),
    ).rejects.toMatchObject({
      code: "SERVICE_UNAVAILABLE",
      status: 503,
    });
    expect(calls).toBe(1);
  });

  it("replays Blob and Uint8Array bodies cleanly after 401 refresh with native Request consumption", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();

    for (const makeBody of [
      () => new Uint8Array([11, 22, 33, 44]),
      () => new Blob([new Uint8Array([11, 22, 33, 44])], { type: "image/png" }),
    ]) {
      let uploadCalls = 0;
      let refreshCalls = 0;
      const seenPayloads: Uint8Array[] = [];

      const fetchMock = vi.fn<FetchLike>(async (input, init) => {
        const url = new URL(String(input));
        const headers = new Headers(init?.headers);
        if (url.pathname === "/graphql") {
          refreshCalls += 1;
          return new Response(
            JSON.stringify({
              data: {
                refreshToken: {
                  token: "fresh-jwt",
                  accessToken: "fresh-jwt",
                  refreshToken: "atom_rt_new",
                  accessTokenExpiresAt: future,
                  refreshTokenExpiresAt: future,
                  entityId: "ent-1",
                  sessionId: "sess-1",
                },
              },
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        }

        uploadCalls += 1;
        const req = new Request(url, init);
        seenPayloads.push(new Uint8Array(await req.arrayBuffer()));
        if (headers.get("authorization") === "Bearer stale-jwt") {
          return new Response(JSON.stringify({ error: "expired token" }), {
            status: 401,
            headers: { "content-type": "application/json" },
          });
        }
        expect(headers.get("authorization")).toBe("Bearer fresh-jwt");
        return new Response(
          JSON.stringify({
            id: "file-replayed",
            tenant_id: null,
            owner_id: null,
            name: "replay.bin",
            alias: null,
            size_bytes: 4,
            content_type: "application/octet-stream",
            sha256: "replay-sha",
            public: false,
            url: "https://atom.example.test/files/file-replayed",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z",
          }),
          { status: 201, headers: { "content-type": "application/json" } },
        );
      });

      const store = new MemoryTokenStore({
        accessToken: "stale-jwt",
        accessTokenExpiresAt: future,
        refreshToken: "atom_rt_old",
        refreshTokenExpiresAt: future,
        entityId: "ent-1",
        sessionId: "sess-1",
        tenantId: null,
      });

      const client = new AtomClient({
        baseUrl: "https://atom.example.test",
        tokenStore: store,
        fetch: fetchMock,
      });

      const uploaded = await client.files.upload(makeBody(), {
        name: "replay.bin",
      });
      expect(uploaded.id).toBe("file-replayed");
      expect(uploadCalls).toBe(2);
      expect(refreshCalls).toBe(1);
      expect(seenPayloads).toEqual([
        new Uint8Array([11, 22, 33, 44]),
        new Uint8Array([11, 22, 33, 44]),
      ]);
    }
  });

  it("replays ReadableStream body factories after 401 refresh against a real HTTP server", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const received: Array<{
      method: string;
      auth: string | undefined;
      bytes: Uint8Array;
    }> = [];
    let refreshCount = 0;

    const server = createServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on("data", (chunk: Buffer) => chunks.push(chunk));
      req.on("end", () => {
        const payload = Buffer.concat(chunks);
        if (req.url === "/graphql") {
          refreshCount += 1;
          res.statusCode = 200;
          res.setHeader("content-type", "application/json");
          res.end(
            JSON.stringify({
              data: {
                refreshToken: {
                  token: `fresh-jwt-${refreshCount}`,
                  accessToken: `fresh-jwt-${refreshCount}`,
                  refreshToken: `atom_rt_${refreshCount + 1}`,
                  accessTokenExpiresAt: future,
                  refreshTokenExpiresAt: future,
                  entityId: "ent-1",
                  sessionId: "sess-1",
                },
              },
            }),
          );
          return;
        }

        const auth = req.headers.authorization;
        received.push({
          method: req.method ?? "GET",
          auth,
          bytes: new Uint8Array(payload),
        });
        if (auth === "Bearer stale-jwt" || auth === "Bearer fresh-jwt-1") {
          if (
            (req.method === "POST" && auth === "Bearer stale-jwt") ||
            (req.method === "PUT" && auth === "Bearer fresh-jwt-1")
          ) {
            res.statusCode = 401;
            res.setHeader("content-type", "application/json");
            res.end(JSON.stringify({ error: "expired token" }));
            return;
          }
        }

        res.statusCode = req.method === "POST" ? 201 : 200;
        res.setHeader("content-type", "application/json");
        res.end(
          JSON.stringify({
            id: "file-factory",
            tenant_id: null,
            owner_id: null,
            name: "factory.bin",
            alias: null,
            size_bytes: payload.byteLength,
            content_type: "application/octet-stream",
            sha256: "factory-sha",
            public: false,
            url: "http://127.0.0.1/files/file-factory",
            created_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z",
          }),
        );
      });
    });

    await new Promise<void>((resolve) => {
      server.listen(0, "127.0.0.1", () => resolve());
    });

    try {
      const addr = server.address() as AddressInfo;
      const store = new MemoryTokenStore({
        accessToken: "stale-jwt",
        accessTokenExpiresAt: future,
        refreshToken: "atom_rt_1",
        refreshTokenExpiresAt: future,
        entityId: "ent-1",
        sessionId: "sess-1",
        tenantId: null,
      });

      const client = new AtomClient({
        baseUrl: `http://127.0.0.1:${addr.port}`,
        tokenStore: store,
      });

      const makeStream = (bytes: Uint8Array) =>
        new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(bytes);
            controller.close();
          },
        });

      let uploadFactoryCalls = 0;
      const uploaded = await client.files.upload(
        () => {
          uploadFactoryCalls += 1;
          return makeStream(new Uint8Array([1, 2, 3]));
        },
        { name: "factory.bin" },
      );
      expect(uploaded.id).toBe("file-factory");
      expect(uploaded.sizeBytes).toBe(3);
      expect(uploadFactoryCalls).toBe(2);

      let replaceFactoryCalls = 0;
      const replaced = await client.files.replace("file-factory", () => {
        replaceFactoryCalls += 1;
        return makeStream(new Uint8Array([4, 5, 6, 7]));
      });
      expect(replaced.sizeBytes).toBe(4);
      expect(replaceFactoryCalls).toBe(2);
      expect(refreshCount).toBe(2);

      expect(received).toEqual([
        {
          method: "POST",
          auth: "Bearer stale-jwt",
          bytes: new Uint8Array([1, 2, 3]),
        },
        {
          method: "POST",
          auth: "Bearer fresh-jwt-1",
          bytes: new Uint8Array([1, 2, 3]),
        },
        {
          method: "PUT",
          auth: "Bearer fresh-jwt-1",
          bytes: new Uint8Array([4, 5, 6, 7]),
        },
        {
          method: "PUT",
          auth: "Bearer fresh-jwt-2",
          bytes: new Uint8Array([4, 5, 6, 7]),
        },
      ]);

      await expect(
        client.transport.requestRestResponse("/files", {
          method: "POST",
          body: new Uint8Array([1]),
          bodyFactory: () => new Uint8Array([1]),
        }),
      ).rejects.toMatchObject({ code: "BAD_REQUEST" });
    } finally {
      await new Promise<void>((resolve, reject) => {
        server.close((err) => (err ? reject(err) : resolve()));
      });
    }
  });

  it("pre-refreshes expiring tokens before consuming a non-replayable ReadableStream", async () => {
    const soon = new Date(Date.now() + 5_000).toISOString();
    const future = new Date(Date.now() + 3600_000).toISOString();
    const events: string[] = [];

    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = new URL(String(input));
      const headers = new Headers(init?.headers);
      if (url.pathname === "/graphql") {
        events.push("refresh");
        return new Response(
          JSON.stringify({
            data: {
              refreshToken: {
                token: "pre-refreshed-jwt",
                accessToken: "pre-refreshed-jwt",
                refreshToken: "atom_rt_new",
                accessTokenExpiresAt: future,
                refreshTokenExpiresAt: future,
                entityId: "ent-1",
                sessionId: "sess-1",
              },
            },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }

      events.push(`upload:${headers.get("authorization")}`);
      const req = new Request(url, init);
      const bytes = new Uint8Array(await req.arrayBuffer());
      expect(bytes).toEqual(new Uint8Array([7, 8, 9]));
      return new Response(
        JSON.stringify({
          id: "file-pre",
          tenant_id: null,
          owner_id: null,
          name: "pre.bin",
          alias: null,
          size_bytes: 3,
          content_type: "application/octet-stream",
          sha256: "pre-sha",
          public: false,
          url: "https://atom.example.test/files/file-pre",
          created_at: "2026-01-01T00:00:00Z",
          updated_at: "2026-01-01T00:00:00Z",
        }),
        { status: 201, headers: { "content-type": "application/json" } },
      );
    });

    const store = new MemoryTokenStore({
      accessToken: "expiring-jwt",
      accessTokenExpiresAt: soon,
      refreshToken: "atom_rt_1",
      refreshTokenExpiresAt: future,
      entityId: "ent-1",
      sessionId: "sess-1",
      tenantId: null,
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      fetch: fetchMock,
    });

    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([7, 8, 9]));
        controller.close();
      },
    });

    const res = await client.files.upload(stream, { name: "pre.bin" });
    expect(res.id).toBe("file-pre");
    expect(events).toEqual(["refresh", "upload:Bearer pre-refreshed-jwt"]);
  });
});
