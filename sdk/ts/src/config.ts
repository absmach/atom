import type { AtomError } from "./errors.js";
import type { TokenStore } from "./token-store.js";

export type AuthMode = "bearer" | "cookie";

export type FetchLike = (
  input: RequestInfo | URL,
  init?: RequestInit,
) => Promise<Response>;

export interface RetryPolicy {
  maxRetries?: number | undefined;
  baseDelayMs?: number | undefined;
  maxRetryAfterSeconds?: number | undefined;
}

export interface AtomClientOptions {
  baseUrl: string;
  authMode?: AuthMode | undefined;
  accessToken?: string | undefined;
  tokenStore?: TokenStore | undefined;
  activeTenantId?: string | null | undefined;
  autoRefresh?: boolean | undefined;
  refreshSkewSeconds?: number | undefined;
  onSessionExpired?: ((error: AtomError) => void) | undefined;
  fetch?: FetchLike | undefined;
  requestIdFactory?: (() => string) | undefined;
  retry?: RetryPolicy | undefined;
}

export function normalizeBaseUrl(baseUrl: string): string {
  const trimmed = baseUrl.trim();
  if (trimmed.length === 0) {
    throw new Error("baseUrl must be a non-empty URL");
  }
  return trimmed.replace(/\/+$/, "");
}

export function defaultRequestId(): string {
  return crypto.randomUUID();
}

export function isTokenExpiringSoon(
  expiresAt: string,
  skewSeconds = 15,
): boolean {
  const expiresMs = Date.parse(expiresAt);
  if (!Number.isFinite(expiresMs)) {
    return false;
  }
  return expiresMs - Date.now() <= skewSeconds * 1000;
}

export function decodeJwtTenantId(token: string): string | null {
  const parts = token.split(".");
  const payloadSegment = parts[1];
  if (parts.length !== 3 || !payloadSegment) {
    return null;
  }
  try {
    const base64 = payloadSegment.replace(/-/g, "+").replace(/_/g, "/");
    const padLength = (4 - (base64.length % 4)) % 4;
    const padded = base64 + "=".repeat(padLength);
    const binary = atob(padded);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    const json = new TextDecoder().decode(bytes);
    const parsed: unknown = JSON.parse(json);
    if (
      parsed !== null &&
      typeof parsed === "object" &&
      !Array.isArray(parsed) &&
      "tid" in parsed &&
      typeof (parsed as { tid?: unknown }).tid === "string"
    ) {
      return (parsed as { tid: string }).tid;
    }
  } catch {
    return null;
  }
  return null;
}
