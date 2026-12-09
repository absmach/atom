import { decodeJwtTenantId, defaultRequestId } from "./config.js";
import { AtomError } from "./errors.js";
import type { Transport } from "./transport.js";
import type {
  AuthTokens,
  CurrentSessionResult,
  IntrospectionResult,
  ListWorkspacesOptions,
  LoginInput,
  LoginResult,
  OAuthExchangeInput,
  OAuthLoginResult,
  OAuthStartOptions,
  OAuthStartUrlResult,
  OAuthVerificationInput,
  OAuthVerificationResult,
  PublicAuthConfig,
  SessionRecord,
  SignupInput,
  SignupResult,
  SwitchWorkspaceOptions,
  TenantRoleAssignment,
  WorkspaceList,
} from "./types/auth.js";

interface RawPublicAuthConfig {
  signup_enabled: boolean;
  self_registration_enabled: boolean;
  oauth_providers: string[];
  email_verification_required: boolean;
  dev_allow_unverified_email_login: boolean;
}

interface RawSignupResponse {
  entity_id: string;
  email: string;
  verification_required: boolean;
}

interface RawLoginResponse {
  token: string;
  entity_id: string;
  session_id: string;
  expires_at: string;
  email_verified?: boolean | null;
  verification_required?: boolean;
  access_token: string;
  access_token_expires_at: string;
  refresh_token?: string | null;
  refresh_token_expires_at?: string | null;
}

interface RawOAuthLoginResponse extends RawLoginResponse {
  email: string | null;
  picture: string | null;
}

interface RawOAuthVerificationResponse {
  entity_id: string;
  email: string;
}

interface RawIntrospectionResponse {
  active: true;
  entity_id: string;
  tenant_id: string | null;
  session_id: string | null;
}

interface RawSessionRecord {
  id: string;
  entity_id: string;
  expires_at: string;
  revoked_at: string | null;
  created_at: string;
}

interface GraphqlLoginResponse {
  token: string;
  entityId: string;
  sessionId: string;
  expiresAt: string;
  emailVerified: boolean | null;
  verificationRequired: boolean;
  accessToken: string;
  accessTokenExpiresAt: string;
  refreshToken: string | null;
  refreshTokenExpiresAt: string | null;
}

interface GraphqlTokenPairResponse {
  token: string;
  accessToken: string;
  refreshToken: string;
  accessTokenExpiresAt: string;
  refreshTokenExpiresAt: string;
  entityId: string;
  sessionId: string;
}

const SIGNUP_MUTATION = `
  mutation Signup($input: SignupInput!) {
    signup(input: $input) {
      entityId
      email
      verificationRequired
    }
  }
`;

const LOGIN_MUTATION = `
  mutation Login($input: LoginInput!) {
    login(input: $input) {
      token
      entityId
      sessionId
      expiresAt
      emailVerified
      verificationRequired
      accessToken
      accessTokenExpiresAt
      refreshToken
      refreshTokenExpiresAt
    }
  }
`;

const REFRESH_TOKEN_MUTATION = `
  mutation RefreshToken($input: RefreshTokenInput!) {
    refreshToken(input: $input) {
      token
      accessToken
      refreshToken
      accessTokenExpiresAt
      refreshTokenExpiresAt
      entityId
      sessionId
    }
  }
`;

const LIST_WORKSPACES_QUERY = `
  query ListWorkspaces(
    $id: ID
    $idContains: String
    $q: String
    $name: String
    $alias: String
    $tags: String
    $status: TenantStatus
    $deleted: DeletedFilter
    $order: TenantOrderField
    $dir: SortDir
    $limit: Int
    $offset: Int
  ) {
    tenants(
      id: $id
      idContains: $idContains
      q: $q
      name: $name
      alias: $alias
      tags: $tags
      status: $status
      deleted: $deleted
      order: $order
      dir: $dir
      limit: $limit
      offset: $offset
    ) {
      total
      items {
        id
        name
        alias
        status
        tags
        attributes
        createdBy
        updatedBy
        deletedAt
        deletedBy
        createdAt
        updatedAt
        managedBy
      }
    }
  }
`;

const MY_TENANT_ROLES_QUERY = `
  query MyTenantRoles($tenantId: ID!) {
    myTenantRoles(tenantId: $tenantId) {
      roleId
      roleName
      actions
      assignmentPaths
    }
  }
`;

function normalizeRestLoginResponse(
  raw: RawLoginResponse,
  explicitTenantId?: string | null,
): LoginResult {
  const accessToken = raw.access_token || raw.token;
  const tenantId =
    explicitTenantId !== undefined
      ? explicitTenantId
      : decodeJwtTenantId(accessToken);
  return {
    token: raw.token,
    accessToken,
    accessTokenExpiresAt: raw.access_token_expires_at || raw.expires_at,
    refreshToken: raw.refresh_token ?? null,
    refreshTokenExpiresAt: raw.refresh_token_expires_at ?? null,
    entityId: raw.entity_id,
    sessionId: raw.session_id,
    expiresAt: raw.expires_at,
    emailVerified: raw.email_verified ?? null,
    verificationRequired: raw.verification_required,
    tenantId,
  };
}

function normalizeGraphqlLoginResponse(
  raw: GraphqlLoginResponse,
  explicitTenantId?: string | null,
): LoginResult {
  const accessToken = raw.accessToken || raw.token;
  const tenantId =
    explicitTenantId !== undefined
      ? explicitTenantId
      : decodeJwtTenantId(accessToken);
  return {
    token: raw.token,
    accessToken,
    accessTokenExpiresAt: raw.accessTokenExpiresAt || raw.expiresAt,
    refreshToken: raw.refreshToken ?? null,
    refreshTokenExpiresAt: raw.refreshTokenExpiresAt ?? null,
    entityId: raw.entityId,
    sessionId: raw.sessionId,
    expiresAt: raw.expiresAt,
    emailVerified: raw.emailVerified,
    verificationRequired: raw.verificationRequired,
    tenantId,
  };
}

const DEFAULT_REFRESH_KEY = Symbol("defaultRefresh");

export class AuthClient {
  private readonly transport: Transport;
  private readonly refreshInFlight = new Map<
    string | symbol,
    Promise<AuthTokens>
  >();

  constructor(transport: Transport) {
    this.transport = transport;
    this.transport.setRefreshHandler(() => this.refresh());
  }

  async getPublicConfig(signal?: AbortSignal): Promise<PublicAuthConfig> {
    const raw = await this.transport.requestRestJson<RawPublicAuthConfig>(
      "/auth/public-config",
      {
        method: "GET",
        skipAuth: true,
        signal,
      },
    );
    return {
      signupEnabled: raw.signup_enabled,
      selfRegistrationEnabled: raw.self_registration_enabled,
      oauthProviders: raw.oauth_providers,
      emailVerificationRequired: raw.email_verification_required,
      devAllowUnverifiedEmailLogin: raw.dev_allow_unverified_email_login,
    };
  }

  async signup(input: SignupInput): Promise<SignupResult> {
    if (input.transport === "graphql") {
      const gqlInput: Record<string, unknown> = {
        name: input.name,
        email: input.email,
        password: input.password,
      };
      if (input.attributes !== undefined) {
        gqlInput.attributes = input.attributes;
      }
      const data = await this.transport.graphql<{ signup: SignupResult }>({
        query: SIGNUP_MUTATION,
        variables: { input: gqlInput },
        skipAuth: true,
      });
      return data.signup;
    }

    const restBody: Record<string, unknown> = {
      name: input.name,
      email: input.email,
      password: input.password,
    };
    if (input.attributes !== undefined) {
      restBody.attributes = input.attributes;
    }
    const raw = await this.transport.requestRestJson<RawSignupResponse>(
      "/auth/signup",
      {
        method: "POST",
        json: restBody,
        skipAuth: true,
      },
    );
    return {
      entityId: raw.entity_id,
      email: raw.email,
      verificationRequired: raw.verification_required,
    };
  }

  async login(input: LoginInput): Promise<LoginResult> {
    const mode =
      input.transport ??
      (this.transport.authMode === "cookie" ? "rest" : "graphql");

    let result: LoginResult;
    if (mode === "rest") {
      const body: Record<string, unknown> = {
        identifier: input.identifier,
        secret: input.secret,
        kind: input.kind ?? "password",
      };
      if (input.tenantId !== undefined) {
        body.tenant_id = input.tenantId;
      }
      if (input.tenantAlias !== undefined) {
        body.tenant_alias = input.tenantAlias;
      }
      const raw = await this.transport.requestRestJson<RawLoginResponse>(
        "/auth/login",
        {
          method: "POST",
          json: body,
          skipAuth: true,
        },
      );
      result = normalizeRestLoginResponse(raw, input.tenantId);
    } else {
      const gqlInput: Record<string, unknown> = {
        identifier: input.identifier,
        secret: input.secret,
        kind: input.kind ?? "password",
      };
      if (input.tenantId !== undefined) {
        gqlInput.tenantId = input.tenantId;
      }
      if (input.tenantAlias !== undefined) {
        gqlInput.tenantAlias = input.tenantAlias;
      }
      const data = await this.transport.graphql<{
        login: GraphqlLoginResponse;
      }>({
        query: LOGIN_MUTATION,
        variables: { input: gqlInput },
        skipAuth: true,
      });
      result = normalizeGraphqlLoginResponse(data.login, input.tenantId);
    }

    this.storeSessionTokens(result);
    return result;
  }

  createOAuthStartUrl(
    provider: string,
    options: OAuthStartOptions = {},
  ): OAuthStartUrlResult {
    const trimmedProvider = provider.trim();
    if (trimmedProvider.length === 0) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "OAuth provider must not be empty",
      });
    }
    const clientState = options.clientState ?? defaultRequestId();
    const byteLength = new TextEncoder().encode(clientState).length;
    if (byteLength < 1 || byteLength > 256) {
      throw new AtomError({
        code: "BAD_REQUEST",
        message: "clientState must be between 1 and 256 UTF-8 bytes",
      });
    }

    const url = this.transport.buildUrl(
      `/auth/oauth/${encodeURIComponent(trimmedProvider)}/start`,
      {
        return_to: options.returnTo,
        client_state: clientState,
      },
    );
    return { url, clientState };
  }

  async exchangeOAuthCode(
    input: OAuthExchangeInput,
  ): Promise<OAuthLoginResult> {
    const body: Record<string, unknown> = { code: input.code };
    if (input.clientState !== undefined) {
      body.client_state = input.clientState;
    }
    const raw = await this.transport.requestRestJson<RawOAuthLoginResponse>(
      "/auth/oauth/exchange",
      {
        method: "POST",
        json: body,
        skipAuth: true,
      },
    );
    const base = normalizeRestLoginResponse(raw);
    const result: OAuthLoginResult = {
      ...base,
      email: raw.email ?? null,
      picture: raw.picture ?? null,
    };
    this.storeSessionTokens(result);
    return result;
  }

  async inspectOAuthVerification(
    input: OAuthVerificationInput,
  ): Promise<OAuthVerificationResult> {
    const raw =
      await this.transport.requestRestJson<RawOAuthVerificationResponse>(
        "/auth/oauth/verification",
        {
          method: "POST",
          json: {
            code: input.code,
            client_state: input.clientState,
          },
          skipAuth: true,
        },
      );
    return {
      entityId: raw.entity_id,
      email: raw.email,
    };
  }

  async refresh(refreshTokenOverride?: string): Promise<AuthTokens> {
    const storedRefreshToken = this.transport.getTokens()?.refreshToken;
    const isStoredOverride =
      refreshTokenOverride !== undefined &&
      storedRefreshToken !== undefined &&
      storedRefreshToken !== null &&
      refreshTokenOverride === storedRefreshToken;
    const key =
      refreshTokenOverride === undefined || isStoredOverride
        ? DEFAULT_REFRESH_KEY
        : refreshTokenOverride;
    const existing = this.refreshInFlight.get(key);
    if (existing) {
      return existing;
    }

    const promise = this.executeRefresh(refreshTokenOverride).finally(() => {
      if (this.refreshInFlight.get(key) === promise) {
        this.refreshInFlight.delete(key);
      }
    });
    this.refreshInFlight.set(key, promise);
    return promise;
  }

  private async executeRefresh(
    refreshTokenOverride?: string,
  ): Promise<AuthTokens> {
    const existing = this.transport.getTokens();
    const isStoredSession =
      refreshTokenOverride === undefined ||
      (existing !== null && existing.refreshToken === refreshTokenOverride);
    const tokenToUse = refreshTokenOverride ?? existing?.refreshToken;
    if (!tokenToUse) {
      throw new AtomError({
        code: "UNAUTHENTICATED",
        message: "No refresh token available",
      });
    }

    try {
      const data = await this.transport.graphql<{
        refreshToken: GraphqlTokenPairResponse;
      }>({
        query: REFRESH_TOKEN_MUTATION,
        variables: { input: { refreshToken: tokenToUse } },
        skipAuth: true,
        skipAutoRefresh: true,
        idempotent: false,
      });

      const pair = data.refreshToken;
      const tenantId = isStoredSession
        ? existing?.tenantId !== undefined
          ? existing.tenantId
          : decodeJwtTenantId(pair.accessToken)
        : decodeJwtTenantId(pair.accessToken);
      const updated: AuthTokens = {
        accessToken: pair.accessToken,
        accessTokenExpiresAt: pair.accessTokenExpiresAt,
        refreshToken: pair.refreshToken,
        refreshTokenExpiresAt: pair.refreshTokenExpiresAt,
        entityId: pair.entityId,
        sessionId: pair.sessionId,
        tenantId,
      };
      const current = this.transport.getTokens();
      if (isStoredSession) {
        if (current !== null && current.refreshToken === tokenToUse) {
          this.transport.setTokens(updated);
        }
      } else if (existing === null && current === null) {
        this.transport.setTokens(updated);
      }
      return updated;
    } catch (err) {
      if (isStoredSession && err instanceof AtomError && err.isAuthError()) {
        const current = this.transport.getTokens();
        if (current !== null && current.refreshToken === tokenToUse) {
          this.transport.setTokens(null);
          this.transport.setActiveTenantId(null);
          this.transport.notifySessionExpired(err);
        }
      }
      throw err;
    }
  }

  async logout(): Promise<void> {
    try {
      await this.transport.requestRestResponse("/auth/logout", {
        method: "POST",
        skipAutoRefresh: true,
      });
    } finally {
      this.transport.setTokens(null);
      this.transport.setActiveTenantId(null);
    }
  }

  async introspect(signal?: AbortSignal): Promise<IntrospectionResult> {
    const raw = await this.transport.requestRestJson<RawIntrospectionResponse>(
      "/auth/introspect",
      {
        method: "GET",
        signal,
      },
    );
    return {
      active: raw.active,
      entityId: raw.entity_id,
      tenantId: raw.tenant_id,
      sessionId: raw.session_id,
    };
  }

  async getCurrentSession(signal?: AbortSignal): Promise<CurrentSessionResult> {
    return this.transport.requestRestJson<CurrentSessionResult>(
      "/auth/session",
      {
        method: "GET",
        signal,
      },
    );
  }

  async getSession(id: string, signal?: AbortSignal): Promise<SessionRecord> {
    const raw = await this.transport.requestRestJson<RawSessionRecord>(
      `/auth/sessions/${encodeURIComponent(id)}`,
      {
        method: "GET",
        signal,
      },
    );
    return {
      id: raw.id,
      entityId: raw.entity_id,
      expiresAt: raw.expires_at,
      revokedAt: raw.revoked_at,
      createdAt: raw.created_at,
    };
  }

  async listWorkspaces(
    options: ListWorkspacesOptions = {},
  ): Promise<WorkspaceList> {
    const variables: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(options)) {
      if (value !== undefined) {
        variables[key] = value;
      }
    }
    const data = await this.transport.graphql<{ tenants: WorkspaceList }>({
      query: LIST_WORKSPACES_QUERY,
      variables,
    });
    return data.tenants;
  }

  async getWorkspaceRoles(tenantId: string): Promise<TenantRoleAssignment[]> {
    const data = await this.transport.graphql<{
      myTenantRoles: TenantRoleAssignment[];
    }>({
      query: MY_TENANT_ROLES_QUERY,
      variables: { tenantId },
    });
    return data.myTenantRoles;
  }

  getActiveWorkspaceId(): string | null {
    return this.transport.getActiveTenantId();
  }

  setActiveWorkspace(tenantId: string | null): void {
    this.transport.setActiveTenantId(tenantId);
  }

  async switchWorkspace(
    options: SwitchWorkspaceOptions,
  ): Promise<string | null> {
    if (options.reauthenticate) {
      const loginResult = await this.login({
        identifier: options.reauthenticate.identifier,
        secret: options.reauthenticate.secret,
        kind: options.reauthenticate.kind,
        transport: options.reauthenticate.transport,
        tenantId: options.tenantId,
        tenantAlias: options.tenantAlias,
      });
      const resolved =
        loginResult.tenantId ??
        decodeJwtTenantId(loginResult.accessToken) ??
        null;
      this.transport.setActiveTenantId(resolved);
      return resolved;
    }

    if (options.tenantId === null) {
      this.transport.setActiveTenantId(null);
      return null;
    }

    if (typeof options.tenantId === "string" && options.tenantId.length > 0) {
      await this.getWorkspaceRoles(options.tenantId);
      this.transport.setActiveTenantId(options.tenantId);
      return options.tenantId;
    }

    throw new AtomError({
      code: "BAD_REQUEST",
      message:
        "switchWorkspace requires a target tenantId, null, or reauthenticate credentials",
    });
  }

  private storeSessionTokens(tokens: AuthTokens): void {
    this.transport.setTokens({
      accessToken: tokens.accessToken,
      accessTokenExpiresAt: tokens.accessTokenExpiresAt,
      refreshToken: tokens.refreshToken ?? null,
      refreshTokenExpiresAt: tokens.refreshTokenExpiresAt ?? null,
      entityId: tokens.entityId,
      sessionId: tokens.sessionId,
      tenantId: tokens.tenantId ?? null,
    });
    if (tokens.tenantId !== undefined) {
      this.transport.setActiveTenantId(tokens.tenantId ?? null);
    }
  }
}
