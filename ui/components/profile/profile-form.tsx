"use client";

import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, KeyRound, Loader2, Trash2 } from "lucide-react";
import * as React from "react";
import { useForm } from "react-hook-form";
import { toast } from "sonner";
import * as z from "zod";

import { DisplayTimeCell } from "@/components/display-time";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { DateTimePicker } from "@/components/ui/date-time-picker";
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { PasswordInput } from "@/components/ui/password-input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { graphqlClient } from "@/lib/graphql/client";
import { Action } from "@/lib/utils";

const ENTITY_QUERY = `
  query ProfileEntity($id: ID!) {
    entity(id: $id) {
      id
      name
      attributes
    }
  }
`;

const UPDATE_ENTITY_MUTATION = `
  mutation UpdateProfileEntity($id: ID!, $input: UpdateEntityInput!) {
    updateEntity(id: $id, input: $input) {
      id
      name
      attributes
    }
  }
`;

const CREDENTIALS_QUERY = `
  query ProfileCredentials($entityId: ID!) {
    credentials(entityId: $entityId) {
      items { id kind }
    }
  }
`;

const REVOKE_CREDENTIAL_MUTATION = `
  mutation RevokeProfileCredential($entityId: ID!, $credentialId: ID!) {
    revokeCredential(entityId: $entityId, credentialId: $credentialId)
  }
`;

const CREATE_PASSWORD_MUTATION = `
  mutation CreateProfilePassword($entityId: ID!, $password: String!) {
    createPassword(entityId: $entityId, password: $password)
  }
`;

const ACCESS_TOKENS_QUERY = `
  query ProfileAccessTokens($status: String) {
    accessTokens(status: $status) {
      items {
        credentialId
        name
        description
        identifier
        status
        scoped
        scopes {
          model
          action
          tenantId
          recordId
        }
        expiresAt
        lastUsedAt
        createdAt
      }
      total
    }
  }
`;

const CREATE_ACCESS_TOKEN_MUTATION = `
  mutation CreateAccessToken($input: CreateAccessTokenInput!) {
    createAccessToken(input: $input) {
      credentialId
      token
      name
      description
      expiresAt
    }
  }
`;

const REVOKE_ACCESS_TOKEN_MUTATION = `
  mutation RevokeAccessToken($credentialId: ID!) {
    revokeAccessToken(credentialId: $credentialId)
  }
`;

const REPLACE_ACCESS_TOKEN_SCOPES_MUTATION = `
  mutation ReplaceAccessTokenScopes(
    $credentialId: ID!
    $scopes: [AccessTokenScopeInput!]!
  ) {
    replaceAccessTokenScopes(credentialId: $credentialId, scopes: $scopes)
  }
`;

type EntityData = {
  entity: { id: string; name: string; attributes: Record<string, unknown> };
};

type CredentialsData = {
  credentials: { items: { id: string; kind: string }[] };
};

// One action on the records of one of the app's models, in every tenant or
// one, on every record or one.
type AccessTokenScope = {
  model: string;
  action: string;
  tenantId: string | null;
  recordId: string | null;
};

type AccessToken = {
  credentialId: string;
  name: string;
  description: string | null;
  identifier: string | null;
  status: string;
  scoped: boolean;
  scopes: AccessTokenScope[];
  expiresAt: string | null;
  lastUsedAt: string | null;
  createdAt: string;
};

type AccessTokensData = {
  accessTokens: { items: AccessToken[]; total: number };
};

type CreatedAccessToken = {
  credentialId: string;
  token: string;
  name: string;
  description: string | null;
  expiresAt: string | null;
};

// What a scope narrows: the four record actions. A scoped token never holds
// any other action.
const SCOPE_ACTIONS = ["read", "create", "update", "delete"] as const;
type ScopeAction = (typeof SCOPE_ACTIONS)[number];

// A scope row in the form, edited as raw strings before being translated into
// a GraphQL AccessTokenScopeInput on submit.
type ScopeDraft = {
  // Stable client-only key so React can track editable rows across reorders and
  // removals; never sent to the API (see buildScopeInputs).
  id: string;
  model: string;
  action: ScopeAction;
  tenantId: string;
  recordId: string;
};

function emptyScopeDraft(): ScopeDraft {
  return {
    id: crypto.randomUUID(),
    model: "",
    action: "read",
    tenantId: "",
    recordId: "",
  };
}

function draftsFromScopes(scopes: AccessTokenScope[]): ScopeDraft[] {
  if (scopes.length === 0) {
    return [emptyScopeDraft()];
  }
  return scopes.map((scope) => ({
    id: crypto.randomUUID(),
    model: scope.model,
    action: (SCOPE_ACTIONS.includes(scope.action as ScopeAction)
      ? scope.action
      : "read") as ScopeAction,
    tenantId: scope.tenantId ?? "",
    recordId: scope.recordId ?? "",
  }));
}

const accountSchema = z.object({
  firstName: z.string().min(1, "First name is required"),
  lastName: z.string().min(1, "Last name is required"),
  username: z
    .string()
    .min(1, "Username is required")
    .regex(/^\S+$/, "Username must not contain spaces"),
  email: z.email("Invalid email address"),
});

const passwordSchema = z
  .object({
    newPassword: z.string().min(1, "New password is required"),
    confirmPassword: z.string(),
  })
  .refine((d) => d.newPassword === d.confirmPassword, {
    message: "Passwords do not match",
    path: ["confirmPassword"],
  });

const accessTokenSchema = z.object({
  name: z.string().trim().min(1, "Name is required"),
  description: z.string(),
  expiresAt: z.string(),
});

type AccountValues = z.infer<typeof accountSchema>;
type PasswordValues = z.infer<typeof passwordSchema>;
type AccessTokenValues = z.infer<typeof accessTokenSchema>;

export function ProfileForm({ entityId }: { entityId: string }) {
  const queryClient = useQueryClient();

  const { data, isLoading, error } = useQuery({
    queryKey: ["profile-entity", entityId],
    queryFn: () =>
      graphqlClient<EntityData>({
        query: ENTITY_QUERY,
        variables: { id: entityId },
      }),
  });

  if (isLoading) {
    return (
      <div className="flex items-center gap-2 p-8 text-muted-foreground">
        <Loader2 className="animate-spin size-4" />
        Loading profile…
      </div>
    );
  }

  if (error || !data) {
    return (
      <Alert variant="destructive" className="m-4">
        <AlertDescription>Failed to load profile.</AlertDescription>
      </Alert>
    );
  }

  const { entity } = data;
  const attrs = (entity.attributes ?? {}) as Record<string, unknown>;

  return (
    <div className="max-w-2xl space-y-6 p-6">
      <div>
        <h1 className="text-2xl font-semibold">Profile</h1>
        <p className="text-sm text-muted-foreground">
          Manage your account details and password.
        </p>
      </div>
      <AccountSection
        entityId={entityId}
        defaultValues={{
          firstName: String(attrs.first_name ?? ""),
          lastName: String(attrs.last_name ?? ""),
          username: entity.name,
          email: String(attrs.email ?? ""),
        }}
        onSaved={() =>
          queryClient.invalidateQueries({
            queryKey: ["profile-entity", entityId],
          })
        }
      />
      <PasswordSection entityId={entityId} />
      <AccessTokenSection />
    </div>
  );
}

function AccountSection({
  entityId,
  defaultValues,
  onSaved,
}: {
  entityId: string;
  defaultValues: AccountValues;
  onSaved: () => void;
}) {
  const form = useForm<AccountValues>({
    resolver: zodResolver(accountSchema),
    defaultValues,
  });

  const update = useMutation({
    mutationFn: (values: AccountValues) =>
      graphqlClient({
        query: UPDATE_ENTITY_MUTATION,
        variables: {
          id: entityId,
          input: {
            name: values.username,
            attributes: {
              first_name: values.firstName,
              last_name: values.lastName,
              email: values.email,
            },
          },
        },
      }),
    onSuccess: () => {
      toast.success("Profile updated");
      onSaved();
    },
    onError: (err) => toast.error(err.message),
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Account</CardTitle>
        <CardDescription>Update your name, username and email.</CardDescription>
      </CardHeader>
      <CardContent>
        <Form {...form}>
          <form
            className="grid gap-4"
            onSubmit={form.handleSubmit((v) => update.mutate(v))}
          >
            {form.formState.errors.root ? (
              <Alert variant="destructive">
                <AlertDescription>
                  {form.formState.errors.root.message}
                </AlertDescription>
              </Alert>
            ) : null}
            <div className="grid grid-cols-2 gap-4">
              <FormField
                control={form.control}
                name="firstName"
                render={({ field }) => (
                  <FormItem>
                    <FormLabel>First Name</FormLabel>
                    <FormControl>
                      <Input autoComplete="given-name" {...field} />
                    </FormControl>
                    <FormMessage />
                  </FormItem>
                )}
              />
              <FormField
                control={form.control}
                name="lastName"
                render={({ field }) => (
                  <FormItem>
                    <FormLabel>Last Name</FormLabel>
                    <FormControl>
                      <Input autoComplete="family-name" {...field} />
                    </FormControl>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </div>
            <FormField
              control={form.control}
              name="username"
              render={({ field }) => (
                <FormItem>
                  <FormLabel>Username</FormLabel>
                  <FormControl>
                    <Input autoComplete="username" {...field} />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />
            <FormField
              control={form.control}
              name="email"
              render={({ field }) => (
                <FormItem>
                  <FormLabel>Email</FormLabel>
                  <FormControl>
                    <Input type="email" autoComplete="email" {...field} />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />
            <div className="flex justify-end">
              <Button type="submit" disabled={update.isPending}>
                {update.isPending ? <Loader2 className="animate-spin" /> : null}
                Save changes
              </Button>
            </div>
          </form>
        </Form>
      </CardContent>
    </Card>
  );
}

function PasswordSection({ entityId }: { entityId: string }) {
  const form = useForm<PasswordValues>({
    resolver: zodResolver(passwordSchema),
    defaultValues: { newPassword: "", confirmPassword: "" },
  });

  const changePassword = useMutation({
    mutationFn: async (values: PasswordValues) => {
      const creds = await graphqlClient<CredentialsData>({
        query: CREDENTIALS_QUERY,
        variables: { entityId },
      });
      const passwordCred = creds.credentials.items.find(
        (c) => c.kind === "password",
      );
      if (passwordCred) {
        await graphqlClient({
          query: REVOKE_CREDENTIAL_MUTATION,
          variables: { entityId, credentialId: passwordCred.id },
        });
      }
      await graphqlClient({
        query: CREATE_PASSWORD_MUTATION,
        variables: { entityId, password: values.newPassword },
      });
    },
    onSuccess: () => {
      toast.success("Password updated");
      form.reset();
    },
    onError: (err) => toast.error(err.message),
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Change Password</CardTitle>
        <CardDescription>
          Setting a new password will invalidate your current one.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <Form {...form}>
          <form
            className="grid gap-4"
            onSubmit={form.handleSubmit((v) => changePassword.mutate(v))}
          >
            <FormField
              control={form.control}
              name="newPassword"
              render={({ field }) => (
                <FormItem>
                  <FormLabel>New Password</FormLabel>
                  <FormControl>
                    <PasswordInput autoComplete="new-password" {...field} />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />
            <FormField
              control={form.control}
              name="confirmPassword"
              render={({ field }) => (
                <FormItem>
                  <FormLabel>Confirm Password</FormLabel>
                  <FormControl>
                    <PasswordInput autoComplete="new-password" {...field} />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />
            <div className="flex justify-end">
              <Button type="submit" disabled={changePassword.isPending}>
                {changePassword.isPending ? (
                  <Loader2 className="animate-spin" />
                ) : null}
                Update password
              </Button>
            </div>
          </form>
        </Form>
      </CardContent>
    </Card>
  );
}

function AccessTokenSection() {
  const queryClient = useQueryClient();
  const [createdToken, setCreatedToken] =
    React.useState<CreatedAccessToken | null>(null);
  const [scopes, setScopes] = React.useState<ScopeDraft[]>([emptyScopeDraft()]);
  const form = useForm<AccessTokenValues>({
    resolver: zodResolver(accessTokenSchema),
    defaultValues: { name: "", description: "", expiresAt: "" },
  });

  const [statusFilter, setStatusFilter] = React.useState<
    "all" | "active" | "revoked"
  >("active");

  const { data, error, isLoading } = useQuery({
    queryKey: ["profile-access-tokens", statusFilter],
    queryFn: ({ signal }) =>
      graphqlClient<AccessTokensData>({
        query: ACCESS_TOKENS_QUERY,
        variables: {
          status: statusFilter === "all" ? null : statusFilter,
        },
        signal,
      }),
    staleTime: 15_000,
  });

  const createToken = useMutation({
    mutationFn: async (values: AccessTokenValues) => {
      const scopeInputs = buildScopeInputs(scopes);
      if (scopeInputs.length === 0) {
        throw new Error("Add at least one scope with a model");
      }
      const input: {
        name: string;
        description?: string;
        expiresAt?: string;
        scopes: ReturnType<typeof buildScopeInputs>;
      } = { name: values.name.trim(), scopes: scopeInputs };
      if (values.description.trim()) {
        input.description = values.description.trim();
      }
      if (values.expiresAt.trim()) {
        input.expiresAt = values.expiresAt.trim();
      }
      return graphqlClient<{
        createAccessToken: CreatedAccessToken;
      }>({
        query: CREATE_ACCESS_TOKEN_MUTATION,
        variables: { input },
      });
    },
    onSuccess: (response) => {
      setCreatedToken(response.createAccessToken);
      form.reset({ name: "", description: "", expiresAt: "" });
      setScopes([emptyScopeDraft()]);
      toast.success("Access token created");
      void queryClient.invalidateQueries({
        queryKey: ["profile-access-tokens"],
      });
    },
    onError: (err) => toast.error(err.message),
  });

  const revokeToken = useMutation({
    mutationFn: async (credentialId: string) =>
      graphqlClient({
        query: REVOKE_ACCESS_TOKEN_MUTATION,
        variables: { credentialId },
      }),
    onSuccess: () => {
      toast.success("Access token revoked");
      void queryClient.invalidateQueries({
        queryKey: ["profile-access-tokens"],
      });
    },
    onError: (err) => toast.error(err.message),
  });

  const replaceScopes = useMutation({
    mutationFn: async (args: {
      credentialId: string;
      drafts: ScopeDraft[];
    }) => {
      const scopes = buildScopeInputs(args.drafts);
      if (scopes.length === 0) {
        throw new Error("Add at least one scope with a model");
      }
      return graphqlClient({
        query: REPLACE_ACCESS_TOKEN_SCOPES_MUTATION,
        variables: { credentialId: args.credentialId, scopes },
      });
    },
    onSuccess: () => {
      toast.success("Access token scopes updated");
      void queryClient.invalidateQueries({
        queryKey: ["profile-access-tokens"],
      });
    },
    onError: (err) => toast.error(err.message),
  });

  const tokens = data?.accessTokens.items ?? [];

  function updateScope(index: number, patch: Partial<ScopeDraft>) {
    setScopes((prev) =>
      prev.map((p, i) => (i === index ? { ...p, ...patch } : p)),
    );
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Access Tokens</CardTitle>
        <CardDescription>
          Create scoped tokens for command-line and API access. A token can
          never do more than you may, and only what its scopes below name.
          Scopes are actions on the records of the app's models.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {createdToken ? (
          <AccessTokenReveal
            token={createdToken}
            onDismiss={() => setCreatedToken(null)}
          />
        ) : null}

        <Form {...form}>
          <form
            className="grid gap-4"
            onSubmit={form.handleSubmit((values) => createToken.mutate(values))}
          >
            <div className="grid gap-4 md:grid-cols-[minmax(0,1fr)_minmax(13rem,0.7fr)]">
              <FormField
                control={form.control}
                name="name"
                render={({ field }) => (
                  <FormItem>
                    <FormLabel>Name</FormLabel>
                    <FormControl>
                      <Input
                        autoComplete="off"
                        placeholder="e.g. laptop CLI"
                        {...field}
                      />
                    </FormControl>
                    <FormMessage />
                  </FormItem>
                )}
              />
              <FormField
                control={form.control}
                name="expiresAt"
                render={({ field }) => (
                  <FormItem>
                    <FormLabel>Expires at</FormLabel>
                    <FormControl>
                      <DateTimePicker
                        onChange={field.onChange}
                        placeholder="No expiry"
                        value={field.value || undefined}
                      />
                    </FormControl>
                    <FormMessage />
                  </FormItem>
                )}
              />
            </div>
            <FormField
              control={form.control}
              name="description"
              render={({ field }) => (
                <FormItem>
                  <FormLabel>Description</FormLabel>
                  <FormControl>
                    <Textarea
                      className="min-h-20"
                      placeholder="Optional"
                      {...field}
                    />
                  </FormControl>
                  <FormMessage />
                </FormItem>
              )}
            />

            <div className="grid gap-3">
              <div className="flex items-center justify-between">
                <span className="text-sm font-medium">Scopes</span>
                <Button
                  onClick={() =>
                    setScopes((prev) => [...prev, emptyScopeDraft()])
                  }
                  size="sm"
                  type="button"
                  variant="outline"
                >
                  Add scope
                </Button>
              </div>
              {scopes.map((scope, index) => (
                <ScopeDraftRow
                  key={scope.id}
                  scope={scope}
                  canRemove={scopes.length > 1}
                  onChange={(patch) => updateScope(index, patch)}
                  onRemove={() =>
                    setScopes((prev) => prev.filter((_, i) => i !== index))
                  }
                />
              ))}
            </div>

            <div className="flex justify-end">
              <Button type="submit" disabled={createToken.isPending}>
                {createToken.isPending ? (
                  <Loader2 className="animate-spin" />
                ) : (
                  <KeyRound data-icon="inline-start" />
                )}
                Create token
              </Button>
            </div>
          </form>
        </Form>

        <div className="flex items-center justify-end">
          <Select
            onValueChange={(value) =>
              setStatusFilter(value as "all" | "active" | "revoked")
            }
            value={statusFilter}
          >
            <SelectTrigger
              aria-label="Token status filter"
              className="w-32"
              size="sm"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="active">Active</SelectItem>
              <SelectItem value="revoked">Revoked</SelectItem>
              <SelectItem value="all">All</SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div className="rounded-md border">
          {isLoading ? (
            <div className="flex items-center gap-2 p-4 text-sm text-muted-foreground">
              <Loader2 className="size-4 animate-spin" />
              Loading tokens…
            </div>
          ) : error ? (
            <div className="p-4 text-sm text-destructive">
              Failed to load access tokens.
            </div>
          ) : tokens.length === 0 ? (
            <div className="p-4 text-sm text-muted-foreground">
              No access tokens.
            </div>
          ) : (
            <div className="divide-y">
              {tokens.map((token) => (
                <AccessTokenRow
                  key={token.credentialId}
                  token={token}
                  onRevoke={(credentialId) => revokeToken.mutate(credentialId)}
                  revokePending={
                    revokeToken.isPending &&
                    revokeToken.variables === token.credentialId
                  }
                  onReplaceScopes={(drafts) =>
                    replaceScopes.mutateAsync({
                      credentialId: token.credentialId,
                      drafts,
                    })
                  }
                  replacePending={
                    replaceScopes.isPending &&
                    replaceScopes.variables?.credentialId === token.credentialId
                  }
                />
              ))}
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

/// Translate the raw scope drafts into GraphQL inputs, dropping rows with no
/// model and leaving out an empty tenant or record.
function buildScopeInputs(drafts: ScopeDraft[]) {
  const inputs: Array<{
    model: string;
    action: string;
    tenantId?: string;
    recordId?: string;
  }> = [];
  for (const draft of drafts) {
    const model = draft.model.trim();
    if (!model) {
      continue;
    }
    const input: (typeof inputs)[number] = { model, action: draft.action };
    if (draft.tenantId.trim()) {
      input.tenantId = draft.tenantId.trim();
    }
    if (draft.recordId.trim()) {
      input.recordId = draft.recordId.trim();
    }
    inputs.push(input);
  }
  return inputs;
}

function ScopeDraftRow({
  scope,
  canRemove,
  onChange,
  onRemove,
}: {
  scope: ScopeDraft;
  canRemove: boolean;
  onChange: (patch: Partial<ScopeDraft>) => void;
  onRemove: () => void;
}) {
  return (
    <div className="grid gap-2 rounded-md border p-3">
      <div className="grid gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(9rem,auto)_auto] sm:items-end">
        <div className="grid gap-1">
          <Label>Model</Label>
          <Input
            aria-label="Model"
            onChange={(e) => onChange({ model: e.target.value })}
            placeholder="e.g. Device"
            value={scope.model}
          />
        </div>
        <div className="grid gap-1">
          <Label>Action</Label>
          <Select
            onValueChange={(value) =>
              onChange({ action: value as ScopeAction })
            }
            value={scope.action}
          >
            <SelectTrigger aria-label="Action" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SCOPE_ACTIONS.map((action) => (
                <SelectItem key={action} value={action}>
                  {action}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {canRemove ? (
          <Button onClick={onRemove} size="sm" type="button" variant="ghost">
            <Trash2 data-icon="inline-start" />
            Remove
          </Button>
        ) : null}
      </div>
      <div className="grid gap-2 sm:grid-cols-2">
        <div className="grid gap-1">
          <Label>Tenant ID</Label>
          <Input
            aria-label="Tenant ID"
            onChange={(e) => onChange({ tenantId: e.target.value })}
            placeholder="any tenant"
            value={scope.tenantId}
          />
        </div>
        <div className="grid gap-1">
          <Label>Record ID</Label>
          <Input
            aria-label="Record ID"
            onChange={(e) => onChange({ recordId: e.target.value })}
            placeholder="every record"
            value={scope.recordId}
          />
        </div>
      </div>
    </div>
  );
}

function scopeSummary(scope: AccessTokenScope): string {
  let summary = `${scope.action} ${scope.model}`;
  if (scope.recordId) {
    summary += ` record ${scope.recordId}`;
  }
  if (scope.tenantId) {
    summary += ` in tenant ${scope.tenantId}`;
  }
  return summary;
}

function AccessTokenRow({
  token,
  onRevoke,
  revokePending,
  onReplaceScopes,
  replacePending,
}: {
  token: AccessToken;
  onRevoke: (credentialId: string) => void;
  revokePending: boolean;
  onReplaceScopes: (drafts: ScopeDraft[]) => Promise<unknown>;
  replacePending: boolean;
}) {
  const active = token.status === "active";
  const [editing, setEditing] = React.useState(false);
  const [drafts, setDrafts] = React.useState<ScopeDraft[]>(() =>
    draftsFromScopes(token.scopes),
  );

  function startEditing() {
    setDrafts(draftsFromScopes(token.scopes));
    setEditing(true);
  }

  function updateDraft(index: number, patch: Partial<ScopeDraft>) {
    setDrafts((prev) =>
      prev.map((p, i) => (i === index ? { ...p, ...patch } : p)),
    );
  }

  async function save() {
    await onReplaceScopes(drafts);
    setEditing(false);
  }

  return (
    <div className="grid gap-3 p-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-start">
      <div className="min-w-0 space-y-1">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <KeyRound className="size-4 shrink-0 text-muted-foreground" />
          <span className="truncate text-sm font-medium">{token.name}</span>
          <Badge variant={active ? "secondary" : "outline"}>
            {token.status}
          </Badge>
          {token.scoped ? <Badge variant="outline">scoped</Badge> : null}
        </div>
        {token.description ? (
          <p className="text-sm text-muted-foreground">{token.description}</p>
        ) : null}
        {token.scopes.length > 0 ? (
          <ul className="space-y-0.5 text-xs text-muted-foreground">
            {token.scopes.map((scope, index) => (
              <li key={`${scopeSummary(scope)}-${index}`} className="font-mono">
                {scopeSummary(scope)}
              </li>
            ))}
          </ul>
        ) : null}
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          {token.identifier ? (
            <span className="font-mono">{token.identifier}</span>
          ) : null}
          <span>
            Created <DisplayTimeCell time={token.createdAt} />
          </span>
          <span>
            {token.expiresAt ? (
              <DisplayTimeCell action={Action.Expired} time={token.expiresAt} />
            ) : (
              "No expiry"
            )}
          </span>
          <span>
            {token.lastUsedAt ? (
              <>
                Last used <DisplayTimeCell time={token.lastUsedAt} />
              </>
            ) : (
              "Never used"
            )}
          </span>
        </div>

        {editing ? (
          <div className="mt-3 grid gap-2">
            {drafts.map((scope, index) => (
              <ScopeDraftRow
                key={scope.id}
                scope={scope}
                canRemove={drafts.length > 1}
                onChange={(patch) => updateDraft(index, patch)}
                onRemove={() =>
                  setDrafts((prev) => prev.filter((_, i) => i !== index))
                }
              />
            ))}
            <div className="flex flex-wrap gap-2">
              <Button
                onClick={() =>
                  setDrafts((prev) => [...prev, emptyScopeDraft()])
                }
                size="sm"
                type="button"
                variant="outline"
              >
                Add scope
              </Button>
              <Button
                disabled={replacePending}
                onClick={() => void save()}
                size="sm"
                type="button"
              >
                {replacePending ? <Loader2 className="animate-spin" /> : null}
                Save scopes
              </Button>
              <Button
                onClick={() => setEditing(false)}
                size="sm"
                type="button"
                variant="ghost"
              >
                Cancel
              </Button>
            </div>
          </div>
        ) : null}
      </div>
      <div className="flex flex-wrap gap-2 justify-self-start sm:justify-self-end">
        {active && token.scoped && !editing ? (
          <Button
            onClick={startEditing}
            size="sm"
            type="button"
            variant="outline"
          >
            <KeyRound data-icon="inline-start" />
            Edit scopes
          </Button>
        ) : null}
        <Button
          disabled={!active || revokePending}
          onClick={() => onRevoke(token.credentialId)}
          size="sm"
          type="button"
          variant="outline"
        >
          {revokePending ? (
            <Loader2 className="animate-spin" />
          ) : (
            <Trash2 data-icon="inline-start" />
          )}
          Revoke
        </Button>
      </div>
    </div>
  );
}

function AccessTokenReveal({
  token,
  onDismiss,
}: {
  token: CreatedAccessToken;
  onDismiss: () => void;
}) {
  const [copied, setCopied] = React.useState(false);

  async function copy() {
    await navigator.clipboard.writeText(token.token);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  }

  return (
    <Alert>
      <KeyRound className="size-4" />
      <AlertDescription>
        <div className="grid gap-3">
          <div className="font-medium">Access token created — copy it now</div>
          <code className="block break-all rounded-md bg-muted px-3 py-2 font-mono text-xs">
            {token.token}
          </code>
          <div className="flex flex-wrap gap-2">
            <Button onClick={copy} size="sm" type="button" variant="outline">
              <Copy data-icon="inline-start" />
              {copied ? "Copied!" : "Copy"}
            </Button>
            <Button onClick={onDismiss} size="sm" type="button" variant="ghost">
              Dismiss
            </Button>
          </div>
        </div>
      </AlertDescription>
    </Alert>
  );
}
