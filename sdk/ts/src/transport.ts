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
  mapHttpStatusToErrorMeta,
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

export type RestBodyFactory = () =>
  | BodyInit
  | Uint8Array
  | Promise<BodyInit | Uint8Array>;

export interface RestRequestOptions {
  method?: string | undefined;
  query?:
    | Record<string, string | number | boolean | undefined | null>
    | undefined;
  headers?: Record<string, string> | undefined;
  body?: BodyInit | Uint8Array | undefined;
  bodyFactory?: RestBodyFactory | undefined;
  json?: unknown;
  signal?: AbortSignal | undefined;
  skipAuth?: boolean | undefined;
  skipAutoRefresh?: boolean | undefined;
  idempotent?: boolean | undefined;
}

type GraphqlOperationType = "query" | "mutation" | "subscription";

function isGraphqlQueryOperation(
  query: string,
  operationName?: string,
): boolean {
  const len = query.length;
  let pos = 0;

  const skipIgnored = () => {
    while (pos < len) {
      const ch = query[pos];
      if (
        ch === " " ||
        ch === "\t" ||
        ch === "\r" ||
        ch === "\n" ||
        ch === "," ||
        ch === "\ufeff"
      ) {
        pos += 1;
        continue;
      }
      if (ch === "#") {
        pos += 1;
        while (pos < len && query[pos] !== "\n" && query[pos] !== "\r") {
          pos += 1;
        }
        continue;
      }
      break;
    }
  };

  const skipString = () => {
    if (query.startsWith('"""', pos)) {
      pos += 3;
      while (pos < len) {
        if (query.startsWith('\\"""', pos)) {
          pos += 4;
          continue;
        }
        if (query.startsWith('"""', pos)) {
          pos += 3;
          return;
        }
        pos += 1;
      }
      return;
    }
    pos += 1;
    while (pos < len) {
      const ch = query[pos];
      if (ch === "\\") {
        pos += 2;
        continue;
      }
      if (ch === '"') {
        pos += 1;
        return;
      }
      if (ch === "\n" || ch === "\r") {
        return;
      }
      pos += 1;
    }
  };

  const skipBalanced = (openChar: string, closeChar: string): boolean => {
    let depth = 0;
    while (pos < len) {
      const ch = query[pos];
      if (ch === "#") {
        pos += 1;
        while (pos < len && query[pos] !== "\n" && query[pos] !== "\r") {
          pos += 1;
        }
        continue;
      }
      if (ch === '"') {
        skipString();
        continue;
      }
      if (ch === openChar) {
        depth += 1;
        pos += 1;
        continue;
      }
      if (ch === closeChar) {
        depth -= 1;
        pos += 1;
        if (depth === 0) {
          return true;
        }
        continue;
      }
      pos += 1;
    }
    return false;
  };

  const readName = (): string | null => {
    const slice = query.slice(pos);
    const match = /^[_A-Za-z][_0-9A-Za-z]*/.exec(slice);
    if (!match) {
      return null;
    }
    pos += match[0].length;
    return match[0];
  };

  const skipDirectives = (): boolean => {
    for (;;) {
      skipIgnored();
      if (query[pos] !== "@") {
        return true;
      }
      pos += 1;
      if (!readName()) {
        return false;
      }
      skipIgnored();
      if (query[pos] === "(" && !skipBalanced("(", ")")) {
        return false;
      }
    }
  };

  const operations: Array<{
    type: GraphqlOperationType;
    name: string | null;
  }> = [];

  while (pos < len) {
    skipIgnored();
    if (pos >= len) {
      break;
    }

    if (query[pos] === "{") {
      if (!skipBalanced("{", "}")) {
        return false;
      }
      operations.push({ type: "query", name: null });
      continue;
    }

    const keyword = readName();
    if (!keyword) {
      return false;
    }

    if (keyword === "fragment") {
      skipIgnored();
      if (!readName()) {
        return false;
      }
      skipIgnored();
      if (readName() !== "on") {
        return false;
      }
      skipIgnored();
      if (!readName()) {
        return false;
      }
      if (!skipDirectives()) {
        return false;
      }
      skipIgnored();
      if (query[pos] !== "{" || !skipBalanced("{", "}")) {
        return false;
      }
      continue;
    }

    if (
      keyword === "query" ||
      keyword === "mutation" ||
      keyword === "subscription"
    ) {
      skipIgnored();
      const opName = readName();
      for (;;) {
        skipIgnored();
        if (query[pos] === "(") {
          if (!skipBalanced("(", ")")) {
            return false;
          }
          continue;
        }
        if (query[pos] === "@") {
          if (!skipDirectives()) {
            return false;
          }
          continue;
        }
        break;
      }
      skipIgnored();
      if (query[pos] !== "{" || !skipBalanced("{", "}")) {
        return false;
      }
      operations.push({ type: keyword, name: opName });
      continue;
    }

    return false;
  }

  if (operations.length === 0) {
    return false;
  }
  if (operations.length === 1) {
    const [only] = operations;
    if (!only) {
      return false;
    }
    if (operationName !== undefined) {
      return only.name === operationName && only.type === "query";
    }
    return only.type === "query";
  }

  if (operationName === undefined) {
    return false;
  }
  const matching = operations.filter((op) => op.name === operationName);
  return matching.length === 1 && matching[0]?.type === "query";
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

type NodeRequestInit = RequestInit & {
  duplex?: "half";
};

function isReadableStream(value: unknown): value is ReadableStream<unknown> {
  if (
    typeof ReadableStream !== "undefined" &&
    value instanceof ReadableStream
  ) {
    return true;
  }
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { getReader?: unknown }).getReader === "function"
  );
}

interface ResolvedRetryPolicy {
  maxRetries: number;
  baseDelayMs: number;
  maxRetryAfterSeconds: number;
}

function isPreExecutionAuthError<TData>(
  parsed: GraphqlRawResult<TData>,
  status: number,
): boolean {
  if (status !== 200 && status !== 401) {
    return false;
  }
  if (parsed.data !== null) {
    return false;
  }
  const hasAuthError = parsed.errors.some(
    (entry) => entry.extensions?.code === "UNAUTHENTICATED",
  );
  if (!hasAuthError) {
    return false;
  }
  const hasResolverSite = parsed.errors.some(
    (entry) =>
      (Array.isArray(entry.path) && entry.path.length > 0) ||
      (Array.isArray(entry.locations) && entry.locations.length > 0),
  );
  return !hasResolverSite;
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
    if (options.body !== undefined && options.bodyFactory !== undefined) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "Pass either body or bodyFactory, not both",
      });
    }
    const method = (options.method ?? "GET").toUpperCase();
    const isIdempotent =
      options.idempotent ?? (method === "GET" || method === "HEAD");
    const hasNonReplayableBody =
      options.json === undefined &&
      options.bodyFactory === undefined &&
      isReadableStream(options.body);
    const canRetryTransient = isIdempotent && !hasNonReplayableBody;
    const url = this.buildUrl(path, options.query);

    return this.executeWithRetry(
      canRetryTransient,
      options.signal,
      async () => {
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

          const rawBody =
            options.json === undefined && options.bodyFactory !== undefined
              ? await options.bodyFactory()
              : options.body;

          let body: BodyInit | undefined;
          if (options.json !== undefined) {
            if (!headers.has("Content-Type")) {
              headers.set("Content-Type", "application/json");
            }
            body = JSON.stringify(options.json);
          } else if (rawBody instanceof Uint8Array) {
            const copy = new Uint8Array(rawBody.byteLength);
            copy.set(rawBody);
            body = copy.buffer;
          } else if (rawBody !== undefined) {
            body = rawBody;
          }

          const init: NodeRequestInit = {
            method,
            headers,
            signal: options.signal ?? null,
          };
          if (body !== undefined) {
            if (
              options.bodyFactory !== undefined &&
              isReadableStream(body) &&
              body.locked
            ) {
              throw new AtomError({
                code: "BAD_REQUEST",
                message:
                  "bodyFactory returned an already-locked ReadableStream; return a fresh stream on each invocation",
                requestId,
              });
            }
            init.body = body;
            if (isReadableStream(body)) {
              init.duplex = "half";
            }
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
                cause instanceof Error
                  ? cause.message
                  : "Network request failed",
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
            if (hasNonReplayableBody) {
              throw new AtomError({
                code: atomErr.code,
                message: `${atomErr.message}. Non-replayable ReadableStream request bodies cannot be replayed after token refresh; pass a replayable body (such as Uint8Array, ArrayBuffer, or Blob), provide a body factory function, or refresh authentication before sending.`,
                retryable: false,
                retryAfterSeconds: atomErr.retryAfterSeconds,
                requestId: atomErr.requestId,
                status: atomErr.status,
                cause: atomErr,
              });
            }
            authRetried = true;
            await this.refreshHandler?.();
            continue;
          }
          throw atomErr;
        }
      },
    );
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
      request.idempotent ??
      isGraphqlQueryOperation(request.query, request.operationName);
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
          const retryAfterHeader = response.headers.get("retry-after");

          let parsed: GraphqlRawResult<TData>;
          try {
            const rawPayload: unknown = await response.json();
            parsed = parseGraphqlEnvelope<TData>(
              rawPayload,
              responseRequestId,
              response.status,
              retryAfterHeader,
            );
          } catch (cause) {
            if (!response.ok) {
              const meta = mapHttpStatusToErrorMeta(
                response.status,
                retryAfterHeader,
              );
              parsed = {
                data: null,
                errors: [
                  {
                    message: `GraphQL request failed with status ${response.status}`,
                    extensions: {
                      code: meta.code,
                      retryable: meta.retryable,
                      requestId: responseRequestId,
                      ...(meta.retryAfterSeconds !== undefined
                        ? { retryAfterSeconds: meta.retryAfterSeconds }
                        : {}),
                    },
                  },
                ],
                requestId: responseRequestId,
                status: response.status,
              };
            } else {
              throw new AtomError({
                code: "INTERNAL",
                message: "GraphQL response body was not valid JSON",
                retryable: false,
                requestId: responseRequestId,
                status: response.status,
                cause,
              });
            }
          }

          const hasAuthError = parsed.errors.some(
            (entry) => entry.extensions?.code === "UNAUTHENTICATED",
          );
          const canReplayAuthError =
            isIdempotent || isPreExecutionAuthError(parsed, response.status);

          if (
            hasAuthError &&
            canReplayAuthError &&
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
      throw atomErrorFromGraphql(result, result.status);
    }
    return result.data as TData;
  }
}
