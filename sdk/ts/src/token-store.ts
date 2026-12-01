import { isRecord } from "./errors.js";
import type { AuthTokens } from "./types/auth.js";

export interface TokenStore {
  get(): AuthTokens | null;
  set(tokens: AuthTokens | null): void;
}

export class MemoryTokenStore implements TokenStore {
  private tokens: AuthTokens | null;

  constructor(initialTokens: AuthTokens | null = null) {
    this.tokens = initialTokens;
  }

  get(): AuthTokens | null {
    return this.tokens;
  }

  set(tokens: AuthTokens | null): void {
    this.tokens = tokens;
  }
}

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

function isValidStoredTokens(value: unknown): value is AuthTokens {
  if (!isRecord(value)) {
    return false;
  }
  return (
    typeof value.accessToken === "string" &&
    typeof value.accessTokenExpiresAt === "string" &&
    typeof value.entityId === "string" &&
    typeof value.sessionId === "string" &&
    (value.refreshToken === undefined ||
      value.refreshToken === null ||
      typeof value.refreshToken === "string") &&
    (value.refreshTokenExpiresAt === undefined ||
      value.refreshTokenExpiresAt === null ||
      typeof value.refreshTokenExpiresAt === "string") &&
    (value.tenantId === undefined ||
      value.tenantId === null ||
      typeof value.tenantId === "string")
  );
}

export class WebStorageTokenStore implements TokenStore {
  private readonly storage: StorageLike;
  private readonly key: string;

  constructor(storage: StorageLike, key = "atom.sdk.tokens") {
    this.storage = storage;
    this.key = key;
  }

  get(): AuthTokens | null {
    const raw = this.storage.getItem(this.key);
    if (!raw) {
      return null;
    }
    try {
      const parsed: unknown = JSON.parse(raw);
      if (isValidStoredTokens(parsed)) {
        return parsed;
      }
    } catch {
      // Clear corrupted payload below.
    }
    this.storage.removeItem(this.key);
    return null;
  }

  set(tokens: AuthTokens | null): void {
    if (tokens === null) {
      this.storage.removeItem(this.key);
      return;
    }
    this.storage.setItem(this.key, JSON.stringify(tokens));
  }
}
