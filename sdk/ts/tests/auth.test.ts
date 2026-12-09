import { describe, expect, it, vi } from "vitest";
import {
  AtomClient,
  AtomError,
  type FetchLike,
  MemoryTokenStore,
  type StorageLike,
  WebStorageTokenStore,
} from "../src/index.js";

function makeJwt(payload: Record<string, unknown>): string {
  const header = Buffer.from(
    JSON.stringify({ alg: "ES256", typ: "JWT" }),
  ).toString("base64url");
  const body = Buffer.from(JSON.stringify(payload)).toString("base64url");
  return `${header}.${body}.sig`;
}

function jsonResponse(
  body: unknown,
  init: { status?: number; headers?: Record<string, string> } = {},
): Response {
  return new Response(JSON.stringify(body), {
    status: init.status ?? 200,
    headers: {
      "content-type": "application/json",
      ...init.headers,
    },
  });
}

describe("AuthClient & TokenStore", () => {
  it("supports signup, GraphQL bearer login, and JWT tid decoding", async () => {
    const token = makeJwt({ sub: "ent-1", tid: "tenant-1" });
    const future = new Date(Date.now() + 3600_000).toISOString();

    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = String(input);
      if (url.endsWith("/auth/signup")) {
        expect(init?.method).toBe("POST");
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        expect(body.email).toBe("alice@example.com");
        return jsonResponse(
          {
            entity_id: "ent-1",
            email: "alice@example.com",
            verification_required: true,
          },
          { status: 202 },
        );
      }
      if (url.endsWith("/graphql")) {
        const body = JSON.parse(String(init?.body)) as {
          query: string;
          variables: { input: Record<string, unknown> };
        };
        expect(body.query).toContain("mutation Login");
        expect(body.variables.input).toEqual({
          identifier: "alice@example.com",
          secret: "secret123",
          kind: "password",
        });
        return jsonResponse({
          data: {
            login: {
              token,
              accessToken: token,
              accessTokenExpiresAt: future,
              refreshToken: "atom_rt_initial",
              refreshTokenExpiresAt: future,
              entityId: "ent-1",
              sessionId: "sess-1",
              expiresAt: future,
              emailVerified: true,
              verificationRequired: false,
            },
          },
        });
      }
      throw new Error(`Unexpected URL ${url}`);
    });

    const store = new MemoryTokenStore();
    const client = new AtomClient({
      baseUrl: "https://atom.example.test/",
      tokenStore: store,
      fetch: fetchMock,
    });

    const signupRes = await client.auth.signup({
      name: "Alice",
      email: "alice@example.com",
      password: "secret123",
    });
    expect(signupRes).toEqual({
      entityId: "ent-1",
      email: "alice@example.com",
      verificationRequired: true,
    });

    const loginRes = await client.auth.login({
      identifier: "alice@example.com",
      secret: "secret123",
    });
    expect(loginRes.entityId).toBe("ent-1");
    expect(loginRes.tenantId).toBe("tenant-1");
    expect(store.get()?.refreshToken).toBe("atom_rt_initial");
    expect(client.auth.getActiveWorkspaceId()).toBe("tenant-1");
  });

  it("supports REST cookie login mode with credentials=include and no Authorization header", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = String(input);
      expect(init?.credentials).toBe("include");
      const headers = new Headers(init?.headers);
      expect(headers.get("authorization")).toBeNull();

      if (url.endsWith("/auth/login")) {
        return jsonResponse({
          token: "cookie-jwt",
          entity_id: "ent-cookie",
          session_id: "sess-cookie",
          expires_at: future,
          email_verified: true,
          verification_required: false,
          access_token: "cookie-jwt",
          access_token_expires_at: future,
        });
      }
      if (url.endsWith("/auth/session")) {
        return jsonResponse({
          authenticated: true,
          session: {
            entityId: "ent-cookie",
            tenantId: null,
            sessionId: "sess-cookie",
            expiresAt: future,
          },
        });
      }
      throw new Error(`Unexpected URL ${url}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      authMode: "cookie",
      fetch: fetchMock,
    });

    const login = await client.auth.login({
      identifier: "bob@example.com",
      secret: "pw",
    });
    expect(login.entityId).toBe("ent-cookie");

    const session = await client.auth.getCurrentSession();
    expect(session.authenticated).toBe(true);
    expect(session.session.entityId).toBe("ent-cookie");
  });

  it("serializes 5 concurrent 401 GraphQL requests into a single refreshToken mutation without Authorization header", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const expiredJwt = "expired.jwt.token";
    const freshJwt = "fresh.jwt.token";
    let refreshCount = 0;

    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const headers = new Headers(init?.headers);
      const authHeader = headers.get("authorization");
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables?: { input?: { refreshToken?: string } };
      };

      if (body.query.includes("RefreshToken")) {
        refreshCount += 1;
        // CRITICAL: RefreshToken must NEVER send an Authorization header.
        expect(authHeader).toBeNull();
        expect(body.variables?.input?.refreshToken).toBe("atom_rt_1");
        await new Promise((r) => setTimeout(r, 15));
        return jsonResponse({
          data: {
            refreshToken: {
              token: freshJwt,
              accessToken: freshJwt,
              refreshToken: "atom_rt_2",
              accessTokenExpiresAt: future,
              refreshTokenExpiresAt: future,
              entityId: "ent-1",
              sessionId: "sess-1",
            },
          },
        });
      }

      if (authHeader === `Bearer ${expiredJwt}`) {
        return jsonResponse({
          data: null,
          errors: [
            {
              message: "expired token",
              extensions: {
                code: "UNAUTHENTICATED",
                retryable: false,
                requestId: "req-401",
              },
            },
          ],
        });
      }

      expect(authHeader).toBe(`Bearer ${freshJwt}`);
      return jsonResponse({
        data: { health: "ok" },
      });
    });

    const store = new MemoryTokenStore({
      accessToken: expiredJwt,
      accessTokenExpiresAt: future, // force reactive 401 path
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

    const results = await Promise.all([
      client.graphql<{ health: string }>({ query: "{ health }" }),
      client.graphql<{ health: string }>({ query: "{ health }" }),
      client.graphql<{ health: string }>({ query: "{ health }" }),
      client.graphql<{ health: string }>({ query: "{ health }" }),
      client.graphql<{ health: string }>({ query: "{ health }" }),
    ]);

    expect(results).toHaveLength(5);
    for (const r of results) {
      expect(r.health).toBe("ok");
    }
    expect(refreshCount).toBe(1);
    expect(store.get()?.accessToken).toBe(freshJwt);
    expect(store.get()?.refreshToken).toBe("atom_rt_2");
  });

  it("clears TokenStore and fires onSessionExpired when refresh fails with UNAUTHENTICATED", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const soon = new Date(Date.now() + 5_000).toISOString(); // within 15s skew
    const onSessionExpired = vi.fn();

    const fetchMock = vi.fn<FetchLike>(async () =>
      jsonResponse({
        data: null,
        errors: [
          {
            message: "refresh token revoked",
            extensions: {
              code: "UNAUTHENTICATED",
              retryable: false,
              requestId: "req-revoked",
            },
          },
        ],
      }),
    );

    const store = new MemoryTokenStore({
      accessToken: "soon-expiring",
      accessTokenExpiresAt: soon,
      refreshToken: "atom_rt_revoked",
      refreshTokenExpiresAt: future,
      entityId: "ent-1",
      sessionId: "sess-1",
      tenantId: "tenant-1",
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      activeTenantId: "tenant-1",
      onSessionExpired,
      fetch: fetchMock,
    });

    await expect(
      client.graphql({ query: "{ health }" }),
    ).rejects.toBeInstanceOf(AtomError);
    expect(store.get()).toBeNull();
    expect(client.auth.getActiveWorkspaceId()).toBeNull();
    expect(onSessionExpired).toHaveBeenCalledTimes(1);
  });

  it("handles OAuth start URL client_state binding, exchange, and verification", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const fetchMock = vi.fn<FetchLike>(async (input, init) => {
      const url = String(input);
      const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
      if (url.endsWith("/auth/oauth/exchange")) {
        expect(body).toEqual({ code: "code-1", client_state: "state-1" });
        return jsonResponse({
          token: "oauth-jwt",
          access_token: "oauth-jwt",
          access_token_expires_at: future,
          refresh_token: "atom_rt_oauth",
          refresh_token_expires_at: future,
          entity_id: "ent-oauth",
          session_id: "sess-oauth",
          expires_at: future,
          email: "oauth@example.com",
          picture: "https://cdn.example.com/p.png",
        });
      }
      if (url.endsWith("/auth/oauth/verification")) {
        expect(body).toEqual({ code: "vcode-1", client_state: "state-1" });
        return jsonResponse({
          entity_id: "ent-unverified",
          email: "unverified@example.com",
        });
      }
      throw new Error(`Unexpected URL ${url}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      fetch: fetchMock,
    });

    const start = client.auth.createOAuthStartUrl("github", {
      returnTo: "/dashboard",
      clientState: "state-1",
    });
    expect(start.clientState).toBe("state-1");
    expect(start.url).toBe(
      "https://atom.example.test/auth/oauth/github/start?return_to=%2Fdashboard&client_state=state-1",
    );

    expect(() =>
      client.auth.createOAuthStartUrl("github", {
        clientState: "x".repeat(257),
      }),
    ).toThrow(AtomError);

    const exchanged = await client.auth.exchangeOAuthCode({
      code: "code-1",
      clientState: "state-1",
    });
    expect(exchanged.email).toBe("oauth@example.com");
    expect(exchanged.picture).toBe("https://cdn.example.com/p.png");

    const verification = await client.auth.inspectOAuthVerification({
      code: "vcode-1",
      clientState: "state-1",
    });
    expect(verification).toEqual({
      entityId: "ent-unverified",
      email: "unverified@example.com",
    });
  });

  it("clears TokenStore in logout finally block even on 401 and supports introspect/session", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const fetchMock = vi.fn<FetchLike>(async (input) => {
      const url = String(input);
      if (url.endsWith("/auth/introspect")) {
        return jsonResponse({
          active: true,
          entity_id: "ent-1",
          tenant_id: null,
          session_id: "sess-1",
        });
      }
      if (url.endsWith("/auth/sessions/sess-1")) {
        return jsonResponse({
          id: "sess-1",
          entity_id: "ent-1",
          expires_at: future,
          revoked_at: null,
          created_at: future,
        });
      }
      if (url.endsWith("/auth/logout")) {
        return jsonResponse({ error: "expired" }, { status: 401 });
      }
      throw new Error(`Unexpected URL ${url}`);
    });

    const store = new MemoryTokenStore({
      accessToken: "jwt-1",
      accessTokenExpiresAt: future,
      refreshToken: "atom_rt_1",
      entityId: "ent-1",
      sessionId: "sess-1",
      tenantId: "t-1",
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      activeTenantId: "t-1",
      fetch: fetchMock,
    });

    expect(await client.auth.introspect()).toEqual({
      active: true,
      entityId: "ent-1",
      tenantId: null,
      sessionId: "sess-1",
    });
    expect((await client.auth.getSession("sess-1")).entityId).toBe("ent-1");

    await expect(client.auth.logout()).rejects.toBeInstanceOf(AtomError);
    expect(store.get()).toBeNull();
    expect(client.auth.getActiveWorkspaceId()).toBeNull();
  });

  it("switches workspaces via role check for global humans and re-auth for tenant-local users", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables: Record<string, unknown>;
      };

      if (body.query.includes("ListWorkspaces")) {
        return jsonResponse({
          data: {
            tenants: {
              total: 1,
              items: [
                {
                  id: "t-allowed",
                  name: "Acme",
                  alias: "acme",
                  status: "active",
                  tags: [],
                  attributes: {},
                  createdBy: null,
                  updatedBy: null,
                  deletedAt: null,
                  deletedBy: null,
                  createdAt: future,
                  updatedAt: null,
                  managedBy: null,
                },
              ],
            },
          },
        });
      }

      if (body.query.includes("MyTenantRoles")) {
        if (body.variables.tenantId === "t-denied") {
          return jsonResponse({
            data: null,
            errors: [
              {
                message: "forbidden",
                extensions: { code: "FORBIDDEN", retryable: false },
              },
            ],
          });
        }
        return jsonResponse({
          data: {
            myTenantRoles: [
              {
                roleId: "r-1",
                roleName: "member",
                actions: ["read"],
                assignmentPaths: ["direct"],
              },
            ],
          },
        });
      }

      if (body.query.includes("mutation Login")) {
        const input = body.variables.input as Record<string, unknown>;
        expect(input.tenantAlias).toBe("beta");
        const tenantJwt = makeJwt({ sub: "ent-local", tid: "t-beta" });
        return jsonResponse({
          data: {
            login: {
              token: tenantJwt,
              accessToken: tenantJwt,
              accessTokenExpiresAt: future,
              refreshToken: "atom_rt_beta",
              refreshTokenExpiresAt: future,
              entityId: "ent-local",
              sessionId: "sess-beta",
              expiresAt: future,
              emailVerified: true,
              verificationRequired: false,
            },
          },
        });
      }

      throw new Error(`Unexpected query: ${body.query}`);
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      accessToken: "global-human-jwt",
      fetch: fetchMock,
    });

    const workspaces = await client.auth.listWorkspaces();
    expect(workspaces.items[0]?.id).toBe("t-allowed");

    let deniedErr: unknown;
    try {
      await client.auth.switchWorkspace({ tenantId: "t-denied" });
    } catch (err) {
      deniedErr = err;
    }
    expect(deniedErr).toBeInstanceOf(AtomError);
    expect((deniedErr as AtomError).isForbidden()).toBe(true);
    expect(client.auth.getActiveWorkspaceId()).toBeNull();

    const switched = await client.auth.switchWorkspace({
      tenantId: "t-allowed",
    });
    expect(switched).toBe("t-allowed");
    expect(client.auth.getActiveWorkspaceId()).toBe("t-allowed");

    const reauthed = await client.auth.switchWorkspace({
      tenantAlias: "beta",
      reauthenticate: {
        identifier: "user@beta.test",
        secret: "pw",
      },
    });
    expect(reauthed).toBe("t-beta");
  });

  it("persists and validates tokens in WebStorageTokenStore", () => {
    const map = new Map<string, string>();
    const storage: StorageLike = {
      getItem: (k) => map.get(k) ?? null,
      setItem: (k, v) => {
        map.set(k, v);
      },
      removeItem: (k) => {
        map.delete(k);
      },
    };
    const store = new WebStorageTokenStore(storage, "test.tokens");
    expect(store.get()).toBeNull();

    const tokens = {
      accessToken: "a",
      accessTokenExpiresAt: "2030-01-01T00:00:00Z",
      entityId: "e1",
      sessionId: "s1",
      tenantId: null,
    };
    store.set(tokens);
    expect(store.get()).toEqual(tokens);

    map.set("test.tokens", "{not-json");
    expect(store.get()).toBeNull();
    expect(map.has("test.tokens")).toBe(false);
  });

  it("auto-refreshes and retries once when /graphql returns a non-JSON HTTP 401", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    let refreshCount = 0;
    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const headers = new Headers(init?.headers);
      const auth = headers.get("authorization");
      const body = JSON.parse(String(init?.body)) as { query: string };
      if (body.query.includes("RefreshToken")) {
        refreshCount += 1;
        expect(auth).toBeNull();
        return jsonResponse({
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
        });
      }
      if (auth === "Bearer stale-jwt") {
        return new Response("Unauthorized", {
          status: 401,
          headers: { "content-type": "text/plain" },
        });
      }
      expect(auth).toBe("Bearer fresh-jwt");
      return jsonResponse({ data: { health: "ok" } });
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

    const res = await client.graphql<{ health: string }>({
      query: "{ health }",
    });
    expect(res).toEqual({ health: "ok" });
    expect(refreshCount).toBe(1);
    expect(store.get()?.accessToken).toBe("fresh-jwt");
  });

  it("triggers single-flight refresh and retries on HTTP 401 with { data: null } or { data: null, errors: null }", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();

    for (const stalePayload of [{ data: null }, { data: null, errors: null }]) {
      let refreshCount = 0;
      const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
        const headers = new Headers(init?.headers);
        const auth = headers.get("authorization");
        const body = JSON.parse(String(init?.body)) as { query: string };
        if (body.query.includes("RefreshToken")) {
          refreshCount += 1;
          expect(auth).toBeNull();
          await new Promise((r) => setTimeout(r, 10));
          return jsonResponse({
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
          });
        }
        if (auth === "Bearer stale-jwt") {
          return jsonResponse(stalePayload, {
            status: 401,
            headers: { "x-request-id": "req-401-json" },
          });
        }
        expect(auth).toBe("Bearer fresh-jwt");
        return jsonResponse({ data: { ping: true } });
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

      const results = await Promise.all([
        client.graphql<{ ping: boolean }>({ query: "{ ping }" }),
        client.graphql<{ ping: boolean }>({ query: "{ ping }" }),
        client.graphql<{ ping: boolean }>({ query: "{ ping }" }),
      ]);

      expect(results).toEqual([{ ping: true }, { ping: true }, { ping: true }]);
      expect(refreshCount).toBe(1);
      expect(store.get()?.accessToken).toBe("fresh-jwt");
    }
  });

  it("coalesces matching refreshTokenOverride calls without mixing distinct refresh tokens", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const seenTokens: string[] = [];

    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables?: { input?: { refreshToken?: string } };
      };
      expect(body.query).toContain("RefreshToken");
      const token = body.variables?.input?.refreshToken ?? "";
      seenTokens.push(token);
      await new Promise((r) => setTimeout(r, token === "rt-A" ? 20 : 5));
      return jsonResponse({
        data: {
          refreshToken: {
            token: `jwt-for-${token}`,
            accessToken: `jwt-for-${token}`,
            refreshToken: `next-${token}`,
            accessTokenExpiresAt: future,
            refreshTokenExpiresAt: future,
            entityId: `ent-${token}`,
            sessionId: `sess-${token}`,
          },
        },
      });
    });

    const store = new MemoryTokenStore({
      accessToken: "stored-jwt",
      accessTokenExpiresAt: future,
      refreshToken: "rt-stored",
      refreshTokenExpiresAt: future,
      entityId: "ent-stored",
      sessionId: "sess-stored",
      tenantId: null,
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      fetch: fetchMock,
    });

    const [a1, a2, b1, d1, d2] = await Promise.all([
      client.auth.refresh("rt-A"),
      client.auth.refresh("rt-A"),
      client.auth.refresh("rt-B"),
      client.auth.refresh(),
      client.auth.refresh(),
    ]);

    expect(a1.accessToken).toBe("jwt-for-rt-A");
    expect(a2).toEqual(a1);
    expect(b1.accessToken).toBe("jwt-for-rt-B");
    expect(d1.accessToken).toBe("jwt-for-rt-stored");
    expect(d2).toEqual(d1);
    expect(seenTokens.sort()).toEqual(["rt-A", "rt-B", "rt-stored"]);
  });

  it("isolates concurrent refresh() and foreign refresh(override) without tenantId bleed or store clobbering", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const jwtA = makeJwt({ sub: "ent-a", tid: "tenant-a" });
    const jwtB = makeJwt({ sub: "ent-b", tid: "tenant-b" });
    const jwtGlobal = makeJwt({ sub: "ent-global" });
    const seenTokens: string[] = [];

    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables?: { input?: { refreshToken?: string } };
      };
      expect(body.query).toContain("RefreshToken");
      const token = body.variables?.input?.refreshToken ?? "";
      seenTokens.push(token);

      if (token === "rt-user-a") {
        await new Promise((r) => setTimeout(r, 20));
        return jsonResponse({
          data: {
            refreshToken: {
              token: jwtA,
              accessToken: jwtA,
              refreshToken: "rt-user-a-next",
              accessTokenExpiresAt: future,
              refreshTokenExpiresAt: future,
              entityId: "ent-a",
              sessionId: "sess-a",
            },
          },
        });
      }
      if (token === "rt-user-b") {
        await new Promise((r) => setTimeout(r, 5));
        return jsonResponse({
          data: {
            refreshToken: {
              token: jwtB,
              accessToken: jwtB,
              refreshToken: "rt-user-b-next",
              accessTokenExpiresAt: future,
              refreshTokenExpiresAt: future,
              entityId: "ent-b",
              sessionId: "sess-b",
            },
          },
        });
      }
      if (token === "rt-user-global") {
        return jsonResponse({
          data: {
            refreshToken: {
              token: jwtGlobal,
              accessToken: jwtGlobal,
              refreshToken: "rt-user-global-next",
              accessTokenExpiresAt: future,
              refreshTokenExpiresAt: future,
              entityId: "ent-global",
              sessionId: "sess-global",
            },
          },
        });
      }
      throw new Error(`Unexpected refresh token ${token}`);
    });

    const store = new MemoryTokenStore({
      accessToken: "initial-a",
      accessTokenExpiresAt: future,
      refreshToken: "rt-user-a",
      refreshTokenExpiresAt: future,
      entityId: "ent-a",
      sessionId: "sess-a",
      tenantId: "tenant-a",
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      activeTenantId: "tenant-a",
      fetch: fetchMock,
    });

    const [resA, resB, resGlobal] = await Promise.all([
      client.auth.refresh(),
      client.auth.refresh("rt-user-b"),
      client.auth.refresh("rt-user-global"),
    ]);

    expect(resA.entityId).toBe("ent-a");
    expect(resA.tenantId).toBe("tenant-a");
    expect(resB.entityId).toBe("ent-b");
    expect(resB.tenantId).toBe("tenant-b");
    expect(resGlobal.entityId).toBe("ent-global");
    expect(resGlobal.tenantId).toBeNull();

    expect(store.get()).toEqual({
      accessToken: jwtA,
      accessTokenExpiresAt: future,
      refreshToken: "rt-user-a-next",
      refreshTokenExpiresAt: future,
      entityId: "ent-a",
      sessionId: "sess-a",
      tenantId: "tenant-a",
    });
    expect(client.auth.getActiveWorkspaceId()).toBe("tenant-a");
    expect(seenTokens.sort()).toEqual([
      "rt-user-a",
      "rt-user-b",
      "rt-user-global",
    ]);
  });

  it("does not clear active session or fire onSessionExpired when refresh(override) fails with UNAUTHENTICATED", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const onSessionExpired = vi.fn();

    const fetchMock = vi.fn<FetchLike>(async () =>
      jsonResponse({
        data: null,
        errors: [
          {
            message: "invalid override refresh token",
            extensions: {
              code: "UNAUTHENTICATED",
              retryable: false,
              requestId: "req-bogus",
            },
          },
        ],
      }),
    );

    const initialTokens = {
      accessToken: makeJwt({ sub: "ent-a", tid: "tenant-a" }),
      accessTokenExpiresAt: future,
      refreshToken: "rt-user-a",
      refreshTokenExpiresAt: future,
      entityId: "ent-a",
      sessionId: "sess-a",
      tenantId: "tenant-a",
    };
    const store = new MemoryTokenStore(initialTokens);

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      activeTenantId: "tenant-a",
      onSessionExpired,
      fetch: fetchMock,
    });

    await expect(
      client.auth.refresh("atom_rt_bogus_override"),
    ).rejects.toMatchObject({
      code: "UNAUTHENTICATED",
    });

    expect(store.get()).toEqual(initialTokens);
    expect(client.auth.getActiveWorkspaceId()).toBe("tenant-a");
    expect(onSessionExpired).not.toHaveBeenCalled();
  });

  it("coalesces concurrent refresh() and refresh(sameStoredRt) into a single RefreshToken request", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();
    const freshJwt = makeJwt({ sub: "ent-a", tid: "tenant-a" });
    let refreshCount = 0;

    const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as {
        query: string;
        variables?: { input?: { refreshToken?: string } };
      };
      expect(body.query).toContain("RefreshToken");
      expect(body.variables?.input?.refreshToken).toBe("rt-stored-1");
      refreshCount += 1;
      await new Promise((r) => setTimeout(r, 15));
      return jsonResponse({
        data: {
          refreshToken: {
            token: freshJwt,
            accessToken: freshJwt,
            refreshToken: "rt-stored-2",
            accessTokenExpiresAt: future,
            refreshTokenExpiresAt: future,
            entityId: "ent-a",
            sessionId: "sess-a",
          },
        },
      });
    });

    const store = new MemoryTokenStore({
      accessToken: "old-jwt",
      accessTokenExpiresAt: future,
      refreshToken: "rt-stored-1",
      refreshTokenExpiresAt: future,
      entityId: "ent-a",
      sessionId: "sess-a",
      tenantId: "tenant-a",
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      tokenStore: store,
      activeTenantId: "tenant-a",
      fetch: fetchMock,
    });

    const [r1, r2, r3] = await Promise.all([
      client.auth.refresh(),
      client.auth.refresh("rt-stored-1"),
      client.auth.refresh("rt-stored-1"),
    ]);

    expect(refreshCount).toBe(1);
    expect(r2).toEqual(r1);
    expect(r3).toEqual(r1);
    expect(store.get()?.refreshToken).toBe("rt-stored-2");
    expect(store.get()?.tenantId).toBe("tenant-a");
  });

  it("does not refresh or replay non-idempotent mutations on resolver-level UNAUTHENTICATED errors", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();

    for (const scenario of [
      {
        name: "multi-field mutation with partialData and path",
        payload: {
          data: {
            createResource: { id: "res-1" },
            login: null,
          },
          errors: [
            {
              message: "invalid credentials",
              path: ["login"],
              locations: [{ line: 1, column: 42 }],
              extensions: {
                code: "UNAUTHENTICATED",
                retryable: false,
                requestId: "req-multi",
              },
            },
          ],
        },
        expectedPartialData: {
          createResource: { id: "res-1" },
          login: null,
        },
      },
      {
        name: "single-field mutation with path and null data",
        payload: {
          data: null,
          errors: [
            {
              message: "invalid credentials",
              path: ["login"],
              extensions: {
                code: "UNAUTHENTICATED",
                retryable: false,
                requestId: "req-single",
              },
            },
          ],
        },
        expectedPartialData: undefined,
      },
    ]) {
      let mutationCount = 0;
      let refreshCount = 0;
      const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
        const body = JSON.parse(String(init?.body)) as { query: string };
        if (body.query.includes("RefreshToken")) {
          refreshCount += 1;
          throw new Error(`Unexpected RefreshToken for ${scenario.name}`);
        }
        mutationCount += 1;
        return jsonResponse(scenario.payload);
      });

      const store = new MemoryTokenStore({
        accessToken: "valid-jwt",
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

      let caught: unknown;
      try {
        await client.graphql({
          query:
            "mutation { createResource(input: {}) { id } login(input: {}) { token } }",
        });
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(AtomError);
      const atomErr = caught as AtomError;
      expect(atomErr.code).toBe("UNAUTHENTICATED");
      expect(atomErr.partialData).toEqual(scenario.expectedPartialData);
      expect(mutationCount).toBe(1);
      expect(refreshCount).toBe(0);
      expect(store.get()?.accessToken).toBe("valid-jwt");
    }
  });

  it("refreshes and replays a non-idempotent mutation once on pre-execution 401 or 200 UNAUTHENTICATED", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();

    for (const preExecResponse of [
      () =>
        jsonResponse(
          {
            data: null,
            errors: [
              {
                message: "expired token",
                extensions: {
                  code: "UNAUTHENTICATED",
                  retryable: false,
                  requestId: "req-pre-401",
                },
              },
            ],
          },
          { status: 401 },
        ),
      () =>
        jsonResponse({
          data: null,
          errors: [
            {
              message: "expired token",
              extensions: {
                code: "UNAUTHENTICATED",
                retryable: false,
                requestId: "req-pre-200",
              },
            },
          ],
        }),
    ]) {
      let mutationCount = 0;
      let refreshCount = 0;

      const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
        const headers = new Headers(init?.headers);
        const auth = headers.get("authorization");
        const body = JSON.parse(String(init?.body)) as { query: string };
        if (body.query.includes("RefreshToken")) {
          refreshCount += 1;
          expect(auth).toBeNull();
          return jsonResponse({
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
          });
        }

        mutationCount += 1;
        if (auth === "Bearer stale-jwt") {
          return preExecResponse();
        }
        expect(auth).toBe("Bearer fresh-jwt");
        return jsonResponse({
          data: { createResource: { id: "res-created" } },
        });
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

      const res = await client.graphql<{ createResource: { id: string } }>({
        query: "mutation { createResource(input: {}) { id } }",
      });
      expect(res).toEqual({ createResource: { id: "res-created" } });
      expect(mutationCount).toBe(2);
      expect(refreshCount).toBe(1);
    }
  });

  it("refreshes and replays queries and idempotent: true mutations on UNAUTHENTICATED", async () => {
    const future = new Date(Date.now() + 3600_000).toISOString();

    for (const op of [
      {
        query: "query { viewer { id } }",
        idempotent: undefined,
        expected: { viewer: { id: "ent-1" } },
      },
      {
        query: "mutation { commitObjectChanges(input: {}) { applied } }",
        idempotent: true,
        expected: { commitObjectChanges: { applied: true } },
      },
    ]) {
      let opCount = 0;
      let refreshCount = 0;

      const fetchMock = vi.fn<FetchLike>(async (_input, init) => {
        const headers = new Headers(init?.headers);
        const auth = headers.get("authorization");
        const body = JSON.parse(String(init?.body)) as { query: string };
        if (body.query.includes("RefreshToken")) {
          refreshCount += 1;
          return jsonResponse({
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
          });
        }

        opCount += 1;
        if (auth === "Bearer stale-jwt") {
          return jsonResponse({
            data: null,
            errors: [
              {
                message: "unauthenticated",
                path: [op.idempotent ? "commitObjectChanges" : "viewer"],
                extensions: {
                  code: "UNAUTHENTICATED",
                  retryable: false,
                  requestId: "req-idemp",
                },
              },
            ],
          });
        }
        expect(auth).toBe("Bearer fresh-jwt");
        return jsonResponse({ data: op.expected });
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

      const res = await client.graphql({
        query: op.query,
        ...(op.idempotent !== undefined ? { idempotent: op.idempotent } : {}),
      });
      expect(res).toEqual(op.expected);
      expect(opCount).toBe(2);
      expect(refreshCount).toBe(1);
    }
  });
});
