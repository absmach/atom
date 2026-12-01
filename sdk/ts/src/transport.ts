import {
  type AtomClientOptions,
  type AuthMode,
  defaultRequestId,
  type FetchLike,
  isTokenExpiringSoon,
  normalizeBaseUrl,
} from "./config.js";
import {
  AtomError,
  atomErrorFromGraphql,
  decodeRestError,
  type GraphqlRawResult,
  parseGraphqlEnvelope,
} from "./errors.js";
import { MemoryTokenStore, type TokenStore } from "./token-store.js";
import type { AuthTokens } from "./types/auth.js";

export interface GraphqlRequestOptions {
  query: string;
  variables?: Record<string, unknown> | undefined;
  operationName?: string | undefined;
  signal?: AbortSignal | undefined;
  skipAuth?: boolean | undefined;
  skipAutoRefresh?: boolean | undefined;
  idempotent?: boolean | undefined;
}

export interface RestRequestOptions {
  method?: string | undefined;
  query?:
    | Record<string, string | number | boolean | undefined | null>
    | undefined;
  headers?: Record<string, string> | undefined;
  body?: BodyInit | Uint8Array | undefined;
  json?: unknown;
  signal?: AbortSignal | undefined;
  skipAuth?: boolean | undefined;
  skipAutoRefresh?: boolean | undefined;
  idempotent?: boolean | undefined;
}

function isGraphqlQueryOperation(query: string): boolean {
  const withoutComments = query.replace(/#[^\n]*/g, "").trimStart();
  if (withoutComments.startsWith("mutation")) {
    return false;
  }
  if (withoutComments.startsWith("subscription")) {
    return false;
  }
  return true;
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  if (ms <= 0) {
    return Promise.resolve();
  }
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(signal.reason ?? new Error("Request aborted"));
      return;
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(signal?.reason ?? new Error("Request aborted"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

interface ResolvedRetryPolicy {
  maxRetries: number;
  baseDelayMs: number;
  maxRetryAfterSeconds: number;
}

export class Transport {
  readonly baseUrl: string;
  readonly authMode: AuthMode;
  readonly tokenStore: TokenStore;
  readonly autoRefresh: boolean;
  readonly refreshSkewSeconds: number;
  private readonly staticAccessToken?: string | undefined;
  private readonly fetchFn: FetchLike;
  private readonly requestIdFactory: () => string;
  private readonly retryPolicy: ResolvedRetryPolicy;
  private readonly onSessionExpired?: ((error: AtomError) => void) | undefined;
  private activeTenantId: string | null;
  private refreshHandler?: (() => Promise<AuthTokens>) | undefined;

  constructor(options: AtomClientOptions) {
    this.baseUrl = normalizeBaseUrl(options.baseUrl);
    this.authMode = options.authMode ?? "bearer";
    this.staticAccessToken = options.accessToken;
    this.tokenStore = options.tokenStore ?? new MemoryTokenStore();
    this.activeTenantId = options.activeTenantId ?? null;
    this.autoRefresh = options.autoRefresh ?? this.authMode === "bearer";
    this.refreshSkewSeconds = options.refreshSkewSeconds ?? 15;
    this.onSessionExpired = options.onSessionExpired;
    this.fetchFn = options.fetch ?? globalThis.fetch;
    this.requestIdFactory = options.requestIdFactory ?? defaultRequestId;
    this.retryPolicy = {
      maxRetries: options.retry?.maxRetries ?? 0,
      baseDelayMs: options.retry?.baseDelayMs ?? 250,
      maxRetryAfterSeconds: options.retry?.maxRetryAfterSeconds ?? 30,
    };
  }

  setRefreshHandler(handler: () => Promise<AuthTokens>): void {
    this.refreshHandler = handler;
  }

  getTokens(): AuthTokens | null {
    return this.tokenStore.get();
  }

  setTokens(tokens: AuthTokens | null): void {
    this.tokenStore.set(tokens);
  }

  getActiveTenantId(): string | null {
    return this.activeTenantId;
  }

  setActiveTenantId(tenantId: string | null): void {
    this.activeTenantId = tenantId;
  }

  notifySessionExpired(error: AtomError): void {
    this.onSessionExpired?.(error);
  }

  buildUrl(
    path: string,
    query?: Record<string, string | number | boolean | undefined | null>,
  ): string {
    const normalizedPath = path.startsWith("/") ? path : `/${path}`;
    const url = new URL(`${this.baseUrl}${normalizedPath}`);
    if (query) {
      for (const [key, value] of Object.entries(query)) {
        if (value !== undefined && value !== null) {
          url.searchParams.set(key, String(value));
        }
      }
    }
    return url.toString();
  }

  private canAutoRefresh(
    skipAuth?: boolean,
    skipAutoRefresh?: boolean,
  ): boolean {
    if (
      skipAuth ||
      skipAutoRefresh ||
      !this.autoRefresh ||
      this.staticAccessToken ||
      !this.refreshHandler
    ) {
      return false;
    }
    return Boolean(this.tokenStore.get()?.refreshToken);
  }

  private async maybePreRefresh(
    skipAuth?: boolean,
    skipAutoRefresh?: boolean,
  ): Promise<void> {
    if (!this.canAutoRefresh(skipAuth, skipAutoRefresh)) {
      return;
    }
    const tokens = this.tokenStore.get();
    if (
      tokens?.refreshToken &&
      isTokenExpiringSoon(tokens.accessTokenExpiresAt, this.refreshSkewSeconds)
    ) {
      await this.refreshHandler?.();
    }
  }

  private resolveBearerToken(skipAuth?: boolean): string | undefined {
    if (skipAuth) {
      return undefined;
    }
    if (this.staticAccessToken) {
      return this.staticAccessToken;
    }
    if (this.authMode === "cookie") {
      return undefined;
    }
    return this.tokenStore.get()?.accessToken;
  }

  private computeRetryDelayMs(err: AtomError, attempt: number): number {
    if (err.retryAfterSeconds !== undefined) {
      const capped = Math.min(
        err.retryAfterSeconds,
        this.retryPolicy.maxRetryAfterSeconds,
      );
      return capped * 1000;
    }
    return this.retryPolicy.baseDelayMs * 2 ** attempt;
  }

  private async executeWithRetry<T>(
    isIdempotent: boolean,
    signal: AbortSignal | undefined,
    fn: () => Promise<T>,
  ): Promise<T> {
    let attempt = 0;
    for (;;) {
      try {
        return await fn();
      } catch (err) {
        if (
          err instanceof AtomError &&
          err.retryable &&
          isIdempotent &&
          attempt < this.retryPolicy.maxRetries
        ) {
          const delayMs = this.computeRetryDelayMs(err, attempt);
          attempt += 1;
          await sleep(delayMs, signal);
          continue;
        }
        throw err;
      }
    }
  }

  async requestRestResponse(
    path: string,
    options: RestRequestOptions = {},
  ): Promise<Response> {
    const method = (options.method ?? "GET").toUpperCase();
    const isIdempotent =
      options.idempotent ?? (method === "GET" || method === "HEAD");
    const url = this.buildUrl(path, options.query);

    return this.executeWithRetry(isIdempotent, options.signal, async () => {
      await this.maybePreRefresh(options.skipAuth, options.skipAutoRefresh);

      let authRetried = false;
      for (;;) {
        const requestId = this.requestIdFactory();
        const headers = new Headers(options.headers);
        headers.set("X-Request-ID", requestId);

        const bearer = this.resolveBearerToken(options.skipAuth);
        if (bearer) {
          headers.set("Authorization", `Bearer ${bearer}`);
        } else {
          headers.delete("Authorization");
        }

        let body: BodyInit | undefined;
        if (options.json !== undefined) {
          if (!headers.has("Content-Type")) {
            headers.set("Content-Type", "application/json");
          }
          body = JSON.stringify(options.json);
        } else if (options.body instanceof Uint8Array) {
          const copy = new Uint8Array(options.body.byteLength);
          copy.set(options.body);
          body = copy.buffer;
        } else if (options.body !== undefined) {
          body = options.body;
        }

        const init: RequestInit = {
          method,
          headers,
          signal: options.signal ?? null,
        };
        if (body !== undefined) {
          init.body = body;
        }
        if (this.authMode === "cookie") {
          init.credentials = "include";
        }

        let response: Response;
        try {
          response = await this.fetchFn(url, init);
        } catch (cause) {
          throw new AtomError({
            code: "SERVICE_UNAVAILABLE",
            message:
              cause instanceof Error ? cause.message : "Network request failed",
            retryable: true,
            requestId,
            cause,
          });
        }

        if (response.ok || response.status === 304) {
          return response;
        }

        const atomErr = await decodeRestError(response, requestId);
        if (
          atomErr.isAuthError() &&
          !authRetried &&
          this.canAutoRefresh(options.skipAuth, options.skipAutoRefresh)
        ) {
          authRetried = true;
          await this.refreshHandler?.();
          continue;
        }
        throw atomErr;
      }
    });
  }

  async requestRestJson<T>(
    path: string,
    options: RestRequestOptions = {},
  ): Promise<T> {
    const response = await this.requestRestResponse(path, options);
    const requestId = response.headers.get("x-request-id") ?? undefined;
    try {
      return (await response.json()) as T;
    } catch (cause) {
      throw new AtomError({
        code: "INTERNAL",
        message: "Failed to parse JSON response body",
        retryable: false,
        requestId,
        status: response.status,
        cause,
      });
    }
  }

  async graphqlRaw<TData>(
    request: GraphqlRequestOptions,
  ): Promise<GraphqlRawResult<TData>> {
    const isIdempotent =
      request.idempotent ?? isGraphqlQueryOperation(request.query);
    const url = this.buildUrl("/graphql");

    let retryAttempt = 0;
    for (;;) {
      try {
        await this.maybePreRefresh(request.skipAuth, request.skipAutoRefresh);

        let authRetried = false;
        for (;;) {
          const requestId = this.requestIdFactory();
          const headers = new Headers({
            "Content-Type": "application/json",
            "X-Request-ID": requestId,
          });

          const bearer = this.resolveBearerToken(request.skipAuth);
          if (bearer) {
            headers.set("Authorization", `Bearer ${bearer}`);
          }

          const payloadBody: Record<string, unknown> = {
            query: request.query,
          };
          if (request.variables !== undefined) {
            payloadBody.variables = request.variables;
          }
          if (request.operationName !== undefined) {
            payloadBody.operationName = request.operationName;
          }

          const init: RequestInit = {
            method: "POST",
            headers,
            body: JSON.stringify(payloadBody),
            signal: request.signal ?? null,
          };
          if (this.authMode === "cookie") {
            init.credentials = "include";
          }

          let response: Response;
          try {
            response = await this.fetchFn(url, init);
          } catch (cause) {
            throw new AtomError({
              code: "SERVICE_UNAVAILABLE",
              message:
                cause instanceof Error
                  ? cause.message
                  : "GraphQL network request failed",
              retryable: true,
              requestId,
              cause,
            });
          }

          const responseRequestId =
            response.headers.get("x-request-id") ?? requestId;

          let rawPayload: unknown;
          try {
            rawPayload = await response.json();
          } catch (cause) {
            if (!response.ok) {
              const fallbackResult: GraphqlRawResult<TData> = {
                data: null,
                errors: [
                  {
                    message: `GraphQL request failed with status ${response.status}`,
                    extensions: {
                      code:
                        response.status === 429
                          ? "RATE_LIMITED"
                          : response.status === 503 || response.status === 408
                            ? "SERVICE_UNAVAILABLE"
                            : response.status === 401
                              ? "UNAUTHENTICATED"
                              : "INTERNAL",
                      retryable:
                        response.status === 429 ||
                        response.status === 503 ||
                        response.status === 408,
                      requestId: responseRequestId,
                    },
                  },
                ],
                requestId: responseRequestId,
              };
              const fallbackErr = atomErrorFromGraphql(
                fallbackResult,
                response.status,
              );
              if (
                fallbackErr.retryable &&
                isIdempotent &&
                retryAttempt < this.retryPolicy.maxRetries
              ) {
                const delayMs = this.computeRetryDelayMs(
                  fallbackErr,
                  retryAttempt,
                );
                retryAttempt += 1;
                await sleep(delayMs, request.signal);
                break;
              }
              return fallbackResult;
            }
            throw new AtomError({
              code: "INTERNAL",
              message: "GraphQL response body was not valid JSON",
              retryable: false,
              requestId: responseRequestId,
              status: response.status,
              cause,
            });
          }

          const parsed = parseGraphqlEnvelope<TData>(
            rawPayload,
            responseRequestId,
            response.status,
          );

          const hasAuthError = parsed.errors.some(
            (entry) => entry.extensions?.code === "UNAUTHENTICATED",
          );

          if (
            hasAuthError &&
            !authRetried &&
            this.canAutoRefresh(request.skipAuth, request.skipAutoRefresh)
          ) {
            authRetried = true;
            await this.refreshHandler?.();
            continue;
          }

          if (parsed.errors.length > 0) {
            const firstErr = atomErrorFromGraphql(parsed, response.status);
            if (
              firstErr.retryable &&
              isIdempotent &&
              retryAttempt < this.retryPolicy.maxRetries
            ) {
              const delayMs = this.computeRetryDelayMs(firstErr, retryAttempt);
              retryAttempt += 1;
              await sleep(delayMs, request.signal);
              break;
            }
          }

          return parsed;
        }
      } catch (err) {
        if (
          err instanceof AtomError &&
          err.retryable &&
          isIdempotent &&
          retryAttempt < this.retryPolicy.maxRetries
        ) {
          const delayMs = this.computeRetryDelayMs(err, retryAttempt);
          retryAttempt += 1;
          await sleep(delayMs, request.signal);
          continue;
        }
        throw err;
      }
    }
  }

  async graphql<TData>(request: GraphqlRequestOptions): Promise<TData> {
    const result = await this.graphqlRaw<TData>(request);
    if (result.errors.length > 0) {
      throw atomErrorFromGraphql(result);
    }
    return result.data as TData;
  }
}
