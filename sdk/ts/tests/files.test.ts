import { describe, expect, it, vi } from "vitest";
import { AtomClient, AtomError, type FetchLike } from "../src/index.js";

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
});
