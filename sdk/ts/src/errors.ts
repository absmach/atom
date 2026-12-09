export const ATOM_PUBLIC_ERROR_CODES = [
  "BAD_REQUEST",
  "UNAUTHENTICATED",
  "FORBIDDEN",
  "NOT_FOUND",
  "CONFLICT",
  "PAYLOAD_TOO_LARGE",
  "RATE_LIMITED",
  "SERVICE_UNAVAILABLE",
  "INTERNAL",
] as const;

export const RETRYABLE_PUBLIC_ERROR_CODES = [
  "RATE_LIMITED",
  "SERVICE_UNAVAILABLE",
] as const;

export const ATOM_OBJECT_CHANGE_ERROR_CODES = [
  "REVISION_CONFLICT",
  "LEASE_LOST",
  "LEASE_HELD",
  "IDEMPOTENCY_CONFLICT",
  "CONFIG_MANAGED",
  "OBJECT_CHANGE_FAILED",
] as const;

export type AtomPublicErrorCode = (typeof ATOM_PUBLIC_ERROR_CODES)[number];

export type AtomObjectChangeErrorCode =
  (typeof ATOM_OBJECT_CHANGE_ERROR_CODES)[number];

export type AtomErrorCode =
  | AtomPublicErrorCode
  | AtomObjectChangeErrorCode
  | (string & {});

export interface GraphqlErrorLocation {
  line: number;
  column: number;
}

export interface GraphqlErrorExtensions {
  code?: AtomErrorCode | undefined;
  retryable?: boolean | undefined;
  requestId?: string | undefined;
  retryAfterSeconds?: number | undefined;
  [key: string]: unknown;
}

export interface GraphqlErrorItem {
  message: string;
  locations?: GraphqlErrorLocation[] | undefined;
  path?: Array<string | number> | undefined;
  extensions?: GraphqlErrorExtensions | undefined;
}

export interface GraphqlRawResult<TData> {
  data: TData | null;
  errors: GraphqlErrorItem[];
  requestId?: string | undefined;
  status?: number | undefined;
}

export interface AtomErrorInit {
  code: AtomErrorCode;
  message: string;
  retryable?: boolean | undefined;
  retryAfterSeconds?: number | undefined;
  requestId?: string | undefined;
  status?: number | undefined;
  errors?: readonly GraphqlErrorItem[] | undefined;
  partialData?: unknown;
  cause?: unknown;
}

const CONFLICT_CODES: ReadonlySet<string> = new Set([
  "CONFLICT",
  "REVISION_CONFLICT",
  "IDEMPOTENCY_CONFLICT",
  "CONFIG_MANAGED",
  "LEASE_HELD",
  "LEASE_LOST",
]);

export class AtomError extends Error {
  readonly code: AtomErrorCode;
  readonly retryable: boolean;
  readonly retryAfterSeconds?: number | undefined;
  readonly requestId?: string | undefined;
  readonly status?: number | undefined;
  readonly errors?: readonly GraphqlErrorItem[] | undefined;
  readonly partialData?: unknown;

  constructor(init: AtomErrorInit) {
    super(
      init.message,
      init.cause !== undefined ? { cause: init.cause } : undefined,
    );
    this.name = "AtomError";
    this.code = init.code;
    this.retryable =
      init.retryable ??
      (init.code === "RATE_LIMITED" || init.code === "SERVICE_UNAVAILABLE");
    this.retryAfterSeconds = init.retryAfterSeconds;
    this.requestId = init.requestId;
    this.status = init.status;
    this.errors = init.errors;
    this.partialData = init.partialData;
  }

  isCode(code: AtomErrorCode): boolean {
    return this.code === code;
  }

  isAuthError(): boolean {
    return this.code === "UNAUTHENTICATED";
  }

  isForbidden(): boolean {
    return this.code === "FORBIDDEN";
  }

  isConflict(): boolean {
    return CONFLICT_CODES.has(this.code);
  }

  isRateLimited(): boolean {
    return this.code === "RATE_LIMITED";
  }
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isGraphqlErrorItem(value: unknown): value is GraphqlErrorItem {
  if (!isRecord(value) || typeof value.message !== "string") {
    return false;
  }
  if (
    value.path !== undefined &&
    (!Array.isArray(value.path) ||
      !value.path.every(
        (part) => typeof part === "string" || Number.isInteger(part),
      ))
  ) {
    return false;
  }
  if (value.extensions === undefined) {
    return true;
  }
  if (!isRecord(value.extensions)) {
    return false;
  }
  const { code, retryable, requestId, retryAfterSeconds } = value.extensions;
  return (
    (code === undefined || typeof code === "string") &&
    (retryable === undefined || typeof retryable === "boolean") &&
    (requestId === undefined || typeof requestId === "string") &&
    (retryAfterSeconds === undefined ||
      (typeof retryAfterSeconds === "number" &&
        Number.isFinite(retryAfterSeconds) &&
        retryAfterSeconds >= 0))
  );
}

export function parseRetryAfterSeconds(
  headerValue: string | null | undefined,
): number | undefined {
  if (!headerValue) {
    return undefined;
  }
  const trimmed = headerValue.trim();
  if (/^\d+$/.test(trimmed)) {
    const parsed = Number.parseInt(trimmed, 10);
    return Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
  }
  const dateMs = Date.parse(trimmed);
  if (Number.isFinite(dateMs)) {
    const diffSecs = Math.ceil((dateMs - Date.now()) / 1000);
    return diffSecs > 0 ? diffSecs : 0;
  }
  return undefined;
}

export function mapHttpStatusToErrorMeta(
  status: number,
  retryAfterHeader?: string | null,
): {
  code: AtomPublicErrorCode;
  retryable: boolean;
  retryAfterSeconds?: number | undefined;
} {
  const retryAfterSeconds = parseRetryAfterSeconds(retryAfterHeader);
  switch (status) {
    case 400:
    case 415:
    case 416:
    case 422:
      return { code: "BAD_REQUEST", retryable: false };
    case 401:
      return { code: "UNAUTHENTICATED", retryable: false };
    case 403:
      return { code: "FORBIDDEN", retryable: false };
    case 404:
      return { code: "NOT_FOUND", retryable: false };
    case 409:
      return { code: "CONFLICT", retryable: false };
    case 413:
      return { code: "PAYLOAD_TOO_LARGE", retryable: false };
    case 429:
      return {
        code: "RATE_LIMITED",
        retryable: true,
        retryAfterSeconds,
      };
    case 408:
    case 503:
      return {
        code: "SERVICE_UNAVAILABLE",
        retryable: true,
        retryAfterSeconds,
      };
    default:
      return { code: "INTERNAL", retryable: false };
  }
}

export function parseGraphqlEnvelope<TData>(
  payload: unknown,
  responseRequestId?: string,
  status?: number,
  retryAfterHeader?: string | null,
): GraphqlRawResult<TData> {
  const payloadRecord = isRecord(payload) ? payload : null;
  const hasDataKey = payloadRecord !== null && "data" in payloadRecord;
  const hasValidData =
    !hasDataKey ||
    payloadRecord.data === null ||
    payloadRecord.data === undefined ||
    isRecord(payloadRecord.data);
  const hasErrorsKey = payloadRecord !== null && "errors" in payloadRecord;
  const isHttpError = status !== undefined && status >= 400;
  const hasValidErrorsField = isHttpError
    ? hasErrorsKey &&
      Array.isArray(payloadRecord.errors) &&
      payloadRecord.errors.length > 0 &&
      payloadRecord.errors.every(isGraphqlErrorItem)
    : !hasErrorsKey ||
      payloadRecord.errors === undefined ||
      payloadRecord.errors === null ||
      (Array.isArray(payloadRecord.errors) &&
        payloadRecord.errors.every(isGraphqlErrorItem) &&
        (payloadRecord.errors.length > 0 || hasDataKey));

  if (
    payloadRecord === null ||
    (!hasDataKey && !hasErrorsKey) ||
    !hasValidData ||
    !hasValidErrorsField
  ) {
    const meta = isHttpError
      ? mapHttpStatusToErrorMeta(status, retryAfterHeader)
      : {
          code: "INTERNAL" as const,
          retryable: false,
          retryAfterSeconds: undefined,
        };
    const preservedData =
      payloadRecord !== null &&
      hasDataKey &&
      hasValidData &&
      payloadRecord.data !== undefined
        ? (payloadRecord.data as TData | null)
        : null;
    return {
      data: preservedData,
      errors: [
        {
          message:
            status !== undefined
              ? `GraphQL request failed with status ${status}: malformed response`
              : "GraphQL request failed: malformed response",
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
      status,
    };
  }

  const record = payload as {
    data?: TData | null;
    errors?: GraphqlErrorItem[] | null;
  };
  const headerRetryAfterSeconds = parseRetryAfterSeconds(retryAfterHeader);
  const rawErrors = record.errors ?? [];
  const errors =
    headerRetryAfterSeconds !== undefined && rawErrors.length > 0
      ? rawErrors.map((entry) =>
          entry.extensions?.retryAfterSeconds !== undefined
            ? entry
            : {
                ...entry,
                extensions: {
                  ...entry.extensions,
                  retryAfterSeconds: headerRetryAfterSeconds,
                },
              },
        )
      : rawErrors;
  const requestId =
    errors.find((entry) => entry.extensions?.requestId)?.extensions
      ?.requestId ?? responseRequestId;
  return {
    data: record.data ?? null,
    errors,
    requestId,
    status,
  };
}

export function atomErrorFromGraphql<TData>(
  result: GraphqlRawResult<TData>,
  status?: number,
): AtomError {
  const first = result.errors[0];
  const ext = first?.extensions;
  const code: AtomErrorCode = ext?.code ?? "INTERNAL";
  const retryable =
    ext?.retryable ??
    (code === "RATE_LIMITED" || code === "SERVICE_UNAVAILABLE");
  const requestId = ext?.requestId ?? result.requestId;
  const message =
    result.errors.map((err) => err.message).join("; ") ||
    "GraphQL request failed";

  return new AtomError({
    code,
    message,
    retryable,
    retryAfterSeconds: ext?.retryAfterSeconds,
    requestId,
    status: status ?? result.status,
    errors: result.errors,
    partialData: result.data ?? undefined,
  });
}

export async function decodeRestError(
  response: Response,
  fallbackRequestId?: string,
): Promise<AtomError> {
  const requestId =
    response.headers.get("x-request-id") ?? fallbackRequestId ?? undefined;
  const retryAfterHeader = response.headers.get("retry-after");
  const meta = mapHttpStatusToErrorMeta(response.status, retryAfterHeader);

  let message =
    response.statusText.trim() || `HTTP request failed with ${response.status}`;
  const contentType = response.headers.get("content-type") ?? "";
  try {
    const text = await response.text();
    if (text.trim().length > 0) {
      if (contentType.toLowerCase().includes("application/json")) {
        try {
          const parsed: unknown = JSON.parse(text);
          if (isRecord(parsed) && typeof parsed.error === "string") {
            message = parsed.error;
          } else {
            message = text.trim();
          }
        } catch {
          message = text.trim();
        }
      } else {
        message = text.trim();
      }
    }
  } catch {
    // Keep status fallback message when body cannot be read.
  }

  return new AtomError({
    code: meta.code,
    message,
    retryable: meta.retryable,
    retryAfterSeconds: meta.retryAfterSeconds,
    requestId,
    status: response.status,
  });
}
