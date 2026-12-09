export type AuthKind = "password" | "shared_key";

export type AuthTransport = "rest" | "graphql";

export interface PublicAuthConfig {
  signupEnabled: boolean;
  selfRegistrationEnabled: boolean;
  oauthProviders: string[];
  emailVerificationRequired: boolean;
  devAllowUnverifiedEmailLogin: boolean;
}

export interface SignupInput {
  name: string;
  email: string;
  password: string;
  attributes?: Record<string, unknown> | undefined;
  transport?: AuthTransport | undefined;
}

export interface SignupResult {
  entityId: string;
  email: string;
  verificationRequired: boolean;
}

export interface LoginInput {
  identifier: string;
  secret: string;
  tenantId?: string | null | undefined;
  tenantAlias?: string | null | undefined;
  kind?: AuthKind | undefined;
  transport?: AuthTransport | undefined;
}

export interface AuthTokens {
  accessToken: string;
  accessTokenExpiresAt: string;
  refreshToken?: string | null | undefined;
  refreshTokenExpiresAt?: string | null | undefined;
  entityId: string;
  sessionId: string;
  tenantId?: string | null | undefined;
}

export interface LoginResult extends AuthTokens {
  token: string;
  expiresAt: string;
  emailVerified?: boolean | null | undefined;
  verificationRequired?: boolean | undefined;
}

export interface OAuthStartOptions {
  returnTo?: string | undefined;
  clientState?: string | undefined;
}

export interface OAuthStartUrlResult {
  url: string;
  clientState: string;
}

export interface OAuthExchangeInput {
  code: string;
  clientState?: string | null | undefined;
}

export interface OAuthLoginResult extends LoginResult {
  email: string | null;
  picture: string | null;
}

export interface OAuthVerificationInput {
  code: string;
  clientState: string;
}

export interface OAuthVerificationResult {
  entityId: string;
  email: string;
}

export interface IntrospectionResult {
  active: true;
  entityId: string;
  tenantId: string | null;
  sessionId: string | null;
}

export interface CurrentSessionInfo {
  entityId: string;
  tenantId: string | null;
  sessionId: string | null;
  expiresAt: string | null;
}

export interface CurrentSessionResult {
  authenticated: true;
  session: CurrentSessionInfo;
}

export interface SessionRecord {
  id: string;
  entityId: string;
  expiresAt: string;
  revokedAt: string | null;
  createdAt: string;
}

export type TenantStatus = "active" | "inactive" | "frozen" | "deleted";

export type TenantOrderField =
  | "created_at"
  | "updated_at"
  | "name"
  | "alias"
  | "status";

export type DeletedFilter = "live" | "deleted" | "all";

export type SortDir = "asc" | "desc";

export interface Tenant {
  id: string;
  name: string;
  alias: string | null;
  status: TenantStatus;
  tags: string[];
  attributes: Record<string, unknown>;
  createdBy: string | null;
  updatedBy: string | null;
  deletedAt: string | null;
  deletedBy: string | null;
  createdAt: string;
  updatedAt: string | null;
  managedBy: string | null;
}

export interface ListWorkspacesOptions {
  id?: string | undefined;
  idContains?: string | undefined;
  q?: string | undefined;
  name?: string | undefined;
  alias?: string | undefined;
  tags?: string | undefined;
  status?: TenantStatus | undefined;
  deleted?: DeletedFilter | undefined;
  order?: TenantOrderField | undefined;
  dir?: SortDir | undefined;
  limit?: number | undefined;
  offset?: number | undefined;
}

export interface WorkspaceList {
  items: Tenant[];
  total: number;
}

export interface TenantRoleAssignment {
  roleId: string;
  roleName: string;
  actions: string[];
  assignmentPaths: string[];
}

export interface SwitchWorkspaceReauth {
  identifier: string;
  secret: string;
  kind?: AuthKind | undefined;
  transport?: AuthTransport | undefined;
}

export interface SwitchWorkspaceOptions {
  tenantId?: string | null | undefined;
  tenantAlias?: string | null | undefined;
  reauthenticate?: SwitchWorkspaceReauth | undefined;
}
