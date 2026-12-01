import { describe, expect, it, vi } from "vitest";
import {
  ATOM_OBJECT_CHANGE_ERROR_CODES,
  ATOM_PUBLIC_ERROR_CODES,
  AtomClient,
  AtomError,
  type FetchLike,
  RETRYABLE_PUBLIC_ERROR_CODES,
} from "../src/index.js";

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

async function expectAtomError(promise: Promise<unknown>): Promise<AtomError> {
  try {
    await promise;
  } catch (err) {
    expect(err).toBeInstanceOf(AtomError);
    return err as AtomError;
  }
  expect.unreachable("Expected promise to reject with AtomError");
}

describe("AtomError & transport error decoding", () => {
  it("decodes all 9 frozen public error codes from GraphQL extensions", async () => {
    for (const code of ATOM_PUBLIC_ERROR_CODES) {
      const retryable = (
        RETRYABLE_PUBLIC_ERROR_CODES as readonly string[]
      ).includes(code);
      const fetchMock = vi.fn<FetchLike>(async () =>
        jsonResponse(
          {
            data: null,
            errors: [
              {
                message: `error for ${code}`,
                path: ["resource"],
                extensions: {
                  code,
                  retryable,
                  requestId: `req-${code}`,
                  ...(code === "RATE_LIMITED" ? { retryAfterSeconds: 42 } : {}),
                },
              },
            ],
          },
          {
            headers: { "x-request-id": `req-${code}` },
          },
        ),
      );

      const client = new AtomClient({
        baseUrl: "https://atom.example.test",
        fetch: fetchMock,
      });

      let caught: unknown;
      try {
        await client.graphql({ query: "{ health }" });
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(AtomError);
      const atomErr = caught as AtomError;
      expect(atomErr.code).toBe(code);
      expect(atomErr.isCode(code)).toBe(true);
      expect(atomErr.retryable).toBe(retryable);
      expect(atomErr.requestId).toBe(`req-${code}`);
      expect(atomErr.isAuthError()).toBe(code === "UNAUTHENTICATED");
      expect(atomErr.isForbidden()).toBe(code === "FORBIDDEN");
      expect(atomErr.isConflict()).toBe(code === "CONFLICT");
      expect(atomErr.isRateLimited()).toBe(code === "RATE_LIMITED");
      if (code === "RATE_LIMITED") {
        expect(atomErr.retryAfterSeconds).toBe(42);
      }
    }
  });

  it("decodes all 6 object_changes override codes and classifies conflicts", async () => {
    for (const code of ATOM_OBJECT_CHANGE_ERROR_CODES) {
      const fetchMock = vi.fn<FetchLike>(async () =>
        jsonResponse(
          {
            data: null,
            errors: [
              {
                message: `batch error ${code}`,
                path: ["commitObjectChanges"],
                extensions: {
                  code,
                  retryable: false,
                  requestId: "req-batch-1",
                },
              },
            ],
          },
          { headers: { "x-request-id": "req-batch-1" } },
        ),
      );

      const client = new AtomClient({
        baseUrl: "https://atom.example.test",
        fetch: fetchMock,
      });

      const atomErr = await expectAtomError(
        client.graphql({ query: "mutation { commitObjectChanges }" }),
      );
      expect(atomErr.code).toBe(code);
      expect(atomErr.retryable).toBe(false);
      expect(atomErr.requestId).toBe("req-batch-1");
      if (code !== "OBJECT_CHANGE_FAILED") {
        expect(atomErr.isConflict()).toBe(true);
      }
    }
  });

  it("preserves partialData on GraphQL throw and returns it from graphqlRaw", async () => {
    const fetchMock = vi.fn<FetchLike>(async () =>
      jsonResponse(
        {
          data: { health: "ok", secret: null },
          errors: [
            {
              message: "forbidden",
              path: ["secret"],
              extensions: {
                code: "FORBIDDEN",
                retryable: false,
                requestId: "req-partial",
              },
            },
          ],
        },
        { headers: { "x-request-id": "req-partial" } },
      ),
    );

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      fetch: fetchMock,
    });

    const raw = await client.graphqlRaw<{ health: string; secret: null }>({
      query: "{ health secret }",
    });
    expect(raw.data).toEqual({ health: "ok", secret: null });
    expect(raw.errors).toHaveLength(1);
    expect(raw.requestId).toBe("req-partial");

    try {
      await client.graphql({ query: "{ health secret }" });
      expect.unreachable("should have thrown AtomError");
    } catch (err) {
      expect(err).toBeInstanceOf(AtomError);
      const atomErr = err as AtomError;
      expect(atomErr.partialData).toEqual({ health: "ok", secret: null });
      expect(atomErr.isForbidden()).toBe(true);
    }
  });

  it("normalizes malformed GraphQL/HTML proxy error bodies safely", async () => {
    const fetchMock = vi.fn<FetchLike>(
      async () =>
        new Response("<html><body>502 Bad Gateway</body></html>", {
          status: 503,
          headers: {
            "content-type": "text/html",
            "x-request-id": "req-proxy-503",
          },
        }),
    );

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      fetch: fetchMock,
    });

    const atomErr = await expectAtomError(
      client.graphql({ query: "{ health }" }),
    );
    expect(atomErr.code).toBe("SERVICE_UNAVAILABLE");
    expect(atomErr.retryable).toBe(true);
    expect(atomErr.requestId).toBe("req-proxy-503");
  });

  it("maps REST status codes, Retry-After, and X-Request-ID", async () => {
    const cases: Array<{
      status: number;
      body: string;
      contentType: string;
      retryAfter?: string;
      expectedCode: string;
      expectedRetryable: boolean;
      expectedRetryAfter?: number;
      expectedMessage: string;
    }> = [
      {
        status: 400,
        body: JSON.stringify({ error: "bad payload" }),
        contentType: "application/json",
        expectedCode: "BAD_REQUEST",
        expectedRetryable: false,
        expectedMessage: "bad payload",
      },
      {
        status: 415,
        body: "Expected request with `Content-Type: application/json`",
        contentType: "text/plain",
        expectedCode: "BAD_REQUEST",
        expectedRetryable: false,
        expectedMessage:
          "Expected request with `Content-Type: application/json`",
      },
      {
        status: 422,
        body: "Failed to deserialize JSON",
        contentType: "text/plain",
        expectedCode: "BAD_REQUEST",
        expectedRetryable: false,
        expectedMessage: "Failed to deserialize JSON",
      },
      {
        status: 401,
        body: JSON.stringify({ error: "unauthorized" }),
        contentType: "application/json",
        expectedCode: "UNAUTHENTICATED",
        expectedRetryable: false,
        expectedMessage: "unauthorized",
      },
      {
        status: 403,
        body: JSON.stringify({ error: "forbidden" }),
        contentType: "application/json",
        expectedCode: "FORBIDDEN",
        expectedRetryable: false,
        expectedMessage: "forbidden",
      },
      {
        status: 404,
        body: JSON.stringify({ error: "not found" }),
        contentType: "application/json",
        expectedCode: "NOT_FOUND",
        expectedRetryable: false,
        expectedMessage: "not found",
      },
      {
        status: 409,
        body: JSON.stringify({ error: "already exists" }),
        contentType: "application/json",
        expectedCode: "CONFLICT",
        expectedRetryable: false,
        expectedMessage: "already exists",
      },
      {
        status: 413,
        body: JSON.stringify({ error: "too large" }),
        contentType: "application/json",
        expectedCode: "PAYLOAD_TOO_LARGE",
        expectedRetryable: false,
        expectedMessage: "too large",
      },
      {
        status: 429,
        body: JSON.stringify({ error: "rate limited" }),
        contentType: "application/json",
        retryAfter: "17",
        expectedCode: "RATE_LIMITED",
        expectedRetryable: true,
        expectedRetryAfter: 17,
        expectedMessage: "rate limited",
      },
      {
        status: 503,
        body: JSON.stringify({ error: "db unavailable" }),
        contentType: "application/json",
        expectedCode: "SERVICE_UNAVAILABLE",
        expectedRetryable: true,
        expectedMessage: "db unavailable",
      },
      {
        status: 500,
        body: JSON.stringify({ error: "internal error" }),
        contentType: "application/json",
        expectedCode: "INTERNAL",
        expectedRetryable: false,
        expectedMessage: "internal error",
      },
    ];

    for (const c of cases) {
      const headers: Record<string, string> = {
        "content-type": c.contentType,
        "x-request-id": `rest-${c.status}`,
      };
      if (c.retryAfter) {
        headers["retry-after"] = c.retryAfter;
      }

      const fetchMock = vi.fn<FetchLike>(async (input, init) => {
        const reqHeaders = new Headers(init?.headers);
        expect(reqHeaders.get("x-request-id")).toBe("client-req-123");
        expect(String(input)).toContain("/auth/test");
        return new Response(c.body, { status: c.status, headers });
      });

      const client = new AtomClient({
        baseUrl: "https://atom.example.test",
        fetch: fetchMock,
        requestIdFactory: () => "client-req-123",
      });

      const atomErr = await expectAtomError(
        client.transport.requestRestJson("/auth/test"),
      );
      expect(atomErr.code).toBe(c.expectedCode);
      expect(atomErr.retryable).toBe(c.expectedRetryable);
      expect(atomErr.status).toBe(c.status);
      expect(atomErr.requestId).toBe(`rest-${c.status}`);
      expect(atomErr.message).toBe(c.expectedMessage);
      if (c.expectedRetryAfter !== undefined) {
        expect(atomErr.retryAfterSeconds).toBe(c.expectedRetryAfter);
      }
    }
  });

  it("retries retryable idempotent requests only when maxRetries > 0", async () => {
    let calls = 0;
    const fetchMock = vi.fn<FetchLike>(async () => {
      calls += 1;
      if (calls === 1) {
        return jsonResponse(
          { error: "slow down" },
          { status: 429, headers: { "retry-after": "0" } },
        );
      }
      return jsonResponse({
        signup_enabled: true,
        self_registration_enabled: true,
        oauth_providers: ["github"],
        email_verification_required: false,
        dev_allow_unverified_email_login: false,
      });
    });

    const client = new AtomClient({
      baseUrl: "https://atom.example.test",
      fetch: fetchMock,
      retry: { maxRetries: 1, baseDelayMs: 1 },
    });

    const cfg = await client.auth.getPublicConfig();
    expect(cfg.signupEnabled).toBe(true);
    expect(calls).toBe(2);
  });
});
