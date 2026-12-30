import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProfileForm } from "@/components/profile/profile-form";

const mocks = vi.hoisted(() => ({
  askEmailChange: vi.fn(),
  graphqlClient: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
}));

vi.mock("@/lib/graphql/client", () => ({
  graphqlClient: mocks.graphqlClient,
}));

vi.mock("@/lib/auth/session", () => ({
  viewings: async () => [],
  askEmailChange: mocks.askEmailChange,
}));

vi.mock("sonner", () => ({
  toast: {
    error: mocks.toastError,
    success: mocks.toastSuccess,
  },
}));

function renderProfileForm() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });

  return render(
    <QueryClientProvider client={queryClient}>
      <ProfileForm entityId="entity-1" />
    </QueryClientProvider>,
  );
}

const profileResponse = {
  entity: {
    id: "entity-1",
    name: "alice",
  },
};

const tokensResponse = {
  accessTokens: {
    items: [
      {
        credentialId: "tok-1",
        name: "Laptop CLI",
        description: "Local scripts",
        identifier: "atom_abcdef12",
        status: "active",
        scoped: true,
        scopes: [
          { model: "Human", action: "read", tenantId: null, recordId: null },
        ],
        expiresAt: null,
        lastUsedAt: "2026-06-06T00:00:00Z",
        createdAt: "2026-06-05T00:00:00Z",
      },
    ],
    total: 1,
  },
};

const noTokens = { accessTokens: { items: [], total: 0 } };

const objectTokensResponse = {
  accessTokens: {
    items: [
      {
        credentialId: "tok-object",
        name: "Object CLI",
        description: "Exact object scripts",
        identifier: "atom_object12",
        status: "active",
        scoped: true,
        scopes: [
          {
            model: "Device",
            action: "read",
            tenantId: null,
            recordId: "device-1",
          },
          {
            model: "Device",
            action: "update",
            tenantId: "tenant-1",
            recordId: "device-2",
          },
        ],
        expiresAt: null,
        lastUsedAt: null,
        createdAt: "2026-06-05T00:00:00Z",
      },
    ],
    total: 1,
  },
};

describe("ProfileForm access tokens", () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    // Radix Select relies on pointer-capture and layout APIs jsdom omits.
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.hasPointerCapture ??= () => false;
    Element.prototype.setPointerCapture ??= () => {};
    Element.prototype.releasePointerCapture ??= () => {};
    Element.prototype.scrollIntoView ??= () => {};

    mocks.graphqlClient.mockReset();
    mocks.toastError.mockReset();
    mocks.toastSuccess.mockReset();
    mocks.graphqlClient.mockImplementation(async ({ query }) => {
      if (query.includes("ProfileEntity")) return profileResponse;
      if (query.includes("ConnectedApps")) return noTokens;
      if (query.includes("ProfileAccessTokens")) return tokensResponse;
      if (query.includes("CreateAccessToken")) {
        return {
          createAccessToken: {
            credentialId: "tok-created",
            token: "atom_created_access_token",
            name: "CI runner",
            description: "Build scripts",
            expiresAt: null,
          },
        };
      }
      if (query.includes("RevokeAccessToken")) {
        return { revokeAccessToken: true };
      }
      if (query.includes("ReplaceAccessTokenScopes")) {
        return { replaceAccessTokenScopes: true };
      }
      return {};
    });
  });

  it("saves the username alone: names and email are not kept", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    const username = await screen.findByLabelText("Username");
    await user.clear(username);
    await user.type(username, "alice2");
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    await waitFor(() => {
      const save = mocks.graphqlClient.mock.calls.find(([request]) =>
        request.query.includes("UpdateProfileEntity"),
      );
      expect(save?.[0].variables.input).toEqual({ name: "alice2" });
    });
  });

  it("lists access tokens with their scopes", async () => {
    renderProfileForm();

    expect(await screen.findByText("Access Tokens")).toBeInTheDocument();
    expect(await screen.findByText("Laptop CLI")).toBeInTheDocument();
    expect(screen.getByText("Local scripts")).toBeInTheDocument();
    expect(screen.getByText("atom_abcdef12")).toBeInTheDocument();
    expect(screen.getByText("read Human")).toBeInTheDocument();
  });

  it("renders scopes on one record and in one tenant", async () => {
    mocks.graphqlClient.mockImplementation(async ({ query }) => {
      if (query.includes("ProfileEntity")) return profileResponse;
      if (query.includes("ConnectedApps")) return noTokens;
      if (query.includes("ProfileAccessTokens")) return objectTokensResponse;
      return {};
    });

    renderProfileForm();

    expect(await screen.findByText("Object CLI")).toBeInTheDocument();
    expect(screen.getByText("read Device record device-1")).toBeInTheDocument();
    expect(
      screen.getByText("update Device record device-2 in tenant tenant-1"),
    ).toBeInTheDocument();
  });

  it("creates a token with scopes and without an entity id", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    await screen.findByText("Access Tokens");
    await user.type(screen.getByLabelText("Name"), "CI runner");
    await user.type(screen.getByLabelText("Description"), "Build scripts");
    await user.type(screen.getByLabelText("Model"), "Device");
    await user.clear(screen.getByLabelText("Action"));
    // One of the app's own: a scope is not only for reading and writing.
    await user.type(screen.getByLabelText("Action"), "publish");
    await user.click(screen.getByRole("button", { name: "Create token" }));

    expect(
      await screen.findByText("atom_created_access_token"),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(
        mocks.graphqlClient.mock.calls.some(([request]) => {
          if (!request.query.includes("CreateAccessToken")) return false;
          const input = request.variables.input;
          return (
            input.name === "CI runner" &&
            request.variables.entityId === undefined &&
            Array.isArray(input.scopes) &&
            input.scopes[0].model === "Device" &&
            input.scopes[0].action === "publish" &&
            input.scopes[0].tenantId === undefined &&
            input.scopes[0].recordId === undefined
          );
        }),
      ).toBe(true);
    });
  });

  it("creates a scope on one record in one tenant", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    await screen.findByText("Access Tokens");
    await user.type(screen.getByLabelText("Name"), "Device token");
    await user.type(screen.getByLabelText("Model"), "Device");
    await user.type(screen.getByLabelText("Tenant ID"), "tenant-1");
    await user.type(screen.getByLabelText("Record ID"), "device-1");
    await user.click(screen.getByRole("button", { name: "Create token" }));

    expect(
      await screen.findByText("atom_created_access_token"),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(
        mocks.graphqlClient.mock.calls.some(([request]) => {
          if (!request.query.includes("CreateAccessToken")) return false;
          const scope = request.variables.input.scopes[0];
          return (
            scope.model === "Device" &&
            scope.action === "read" &&
            scope.tenantId === "tenant-1" &&
            scope.recordId === "device-1"
          );
        }),
      ).toBe(true);
    });
  });

  it("blocks creation when no scope names a model", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    await screen.findByText("Access Tokens");
    await user.type(screen.getByLabelText("Name"), "no-scopes");
    await user.click(screen.getByRole("button", { name: "Create token" }));

    await waitFor(() => {
      expect(mocks.toastError).toHaveBeenCalledWith(
        "Add at least one scope with a model",
      );
    });
    expect(
      mocks.graphqlClient.mock.calls.some(([request]) =>
        request.query.includes("CreateAccessToken"),
      ),
    ).toBe(false);
  });

  it("replaces an existing token's scopes in place", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    await user.click(
      await screen.findByRole("button", { name: "Edit scopes" }),
    );

    // The create form also has these fields; the editor's are the last ones.
    const models = screen.getAllByLabelText("Model");
    const model = models[models.length - 1];
    const records = screen.getAllByLabelText("Record ID");
    const record = records[records.length - 1];
    if (!model || !record) {
      throw new Error("expected the scope editor's fields");
    }
    await user.clear(model);
    await user.type(model, "Device");
    await user.type(record, "device-9");
    await user.click(screen.getByRole("button", { name: "Save scopes" }));

    await waitFor(() => {
      expect(
        mocks.graphqlClient.mock.calls.some(([request]) => {
          if (!request.query.includes("ReplaceAccessTokenScopes")) {
            return false;
          }
          const scope = request.variables.scopes[0];
          return (
            request.variables.credentialId === "tok-1" &&
            scope.model === "Device" &&
            scope.action === "read" &&
            scope.recordId === "device-9"
          );
        }),
      ).toBe(true);
    });
  });

  it("revokes an access token by credential id", async () => {
    const user = userEvent.setup();
    renderProfileForm();

    await user.click(await screen.findByRole("button", { name: "Revoke" }));

    await waitFor(() => {
      expect(
        mocks.graphqlClient.mock.calls.some(
          ([request]) =>
            request.query.includes("RevokeAccessToken") &&
            request.variables.credentialId === "tok-1",
        ),
      ).toBe(true);
    });
  });
});

/** What an app's connection looks like. */
const connection = {
  ...tokensResponse.accessTokens.items[0],
  credentialId: "tok-app",
  name: "Planner",
  description: null,
  scopes: [
    { model: "Order", action: "read", tenantId: "t1", recordId: null },
    { model: "Order", action: "update", tenantId: "t1", recordId: null },
  ],
};

describe("ProfileForm connected apps", () => {
  afterEach(cleanup);

  it("lists every app by itself, not as a token, and disconnects one", async () => {
    const other = { ...connection, credentialId: "tok-2", name: "Wiki" };
    const apps = [connection, other];
    mocks.graphqlClient.mockReset();
    mocks.graphqlClient.mockImplementation(async ({ query, variables }) => {
      if (query.includes("ProfileEntity")) return profileResponse;
      if (query.includes("ConnectedApps")) {
        const items = apps.slice(variables.offset, variables.offset + 1);
        return { accessTokens: { items, total: apps.length } };
      }
      if (query.includes("AccessTokens")) return tokensResponse;
      return {};
    });
    renderProfileForm();
    await screen.findByText("Connected apps");
    expect(
      screen.getAllByText("Reads and changes your records in one tenant"),
    ).toHaveLength(2);
    expect(screen.getByText("Wiki")).toBeVisible();
    await screen.findByText("Laptop CLI");
    expect(screen.getAllByText("Planner")).toHaveLength(1);

    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: "Disconnect Planner" }),
    );
    await user.click(screen.getByRole("button", { name: "Disconnect" }));
    await waitFor(() =>
      expect(mocks.graphqlClient).toHaveBeenCalledWith(
        expect.objectContaining({
          query: expect.stringContaining("DisconnectApp"),
          variables: { credentialId: "tok-app" },
        }),
      ),
    );
  });
});

describe("ProfileForm password", () => {
  afterEach(() => {
    cleanup();
  });

  function answer(credentials: { id: string; kind: string; status: string }[]) {
    mocks.graphqlClient.mockReset();
    mocks.toastError.mockReset();
    mocks.toastSuccess.mockReset();
    mocks.graphqlClient.mockImplementation(async ({ query }) => {
      if (query.includes("ProfileEntity")) return profileResponse;
      if (query.includes("ConnectedApps")) return noTokens;
      if (query.includes("ProfileAccessTokens")) return tokensResponse;
      if (query.includes("ProfileCredentials")) {
        return { credentials: { items: credentials } };
      }
      if (query.includes("ChangeProfilePassword")) {
        return { changeOwnPassword: true };
      }
      if (query.includes("CreateProfilePassword")) {
        return { createPassword: true };
      }
      return {};
    });
  }

  const sent = (name: string) =>
    mocks.graphqlClient.mock.calls.filter(([request]) =>
      request.query.includes(name),
    );

  it("changes a password with the current one, revoking nothing", async () => {
    answer([{ id: "pw-1", kind: "password", status: "active" }]);
    const user = userEvent.setup();
    renderProfileForm();

    await user.type(await screen.findByLabelText("Current Password"), "old");
    await user.type(screen.getByLabelText("New Password"), "new-one");
    await user.type(screen.getByLabelText("Confirm Password"), "new-one");
    await user.click(screen.getByRole("button", { name: "Change password" }));

    await waitFor(() => {
      expect(sent("ChangeProfilePassword")[0]?.[0].variables).toEqual({
        currentPassword: "old",
        newPassword: "new-one",
      });
    });
    expect(sent("CreateProfilePassword")).toHaveLength(0);
    expect(sent("revokeCredential")).toHaveLength(0);
    expect(mocks.toastSuccess).toHaveBeenCalledWith("Password changed");
  });

  it("asks for the current password before changing it", async () => {
    answer([{ id: "pw-1", kind: "password", status: "active" }]);
    const user = userEvent.setup();
    renderProfileForm();

    await screen.findByLabelText("Current Password");
    await user.type(screen.getByLabelText("New Password"), "new-one");
    await user.type(screen.getByLabelText("Confirm Password"), "new-one");
    await user.click(screen.getByRole("button", { name: "Change password" }));

    expect(
      await screen.findByText("Current password is required"),
    ).toBeInTheDocument();
    expect(sent("ChangeProfilePassword")).toHaveLength(0);
  });

  it("sets a first password for who has none", async () => {
    answer([{ id: "pw-0", kind: "password", status: "revoked" }]);
    const user = userEvent.setup();
    renderProfileForm();

    await screen.findByText("Set Password");
    expect(screen.queryByLabelText("Current Password")).toBeNull();
    await user.type(screen.getByLabelText("New Password"), "first-one");
    await user.type(screen.getByLabelText("Confirm Password"), "first-one");
    await user.click(screen.getByRole("button", { name: "Set password" }));

    await waitFor(() => {
      expect(sent("CreateProfilePassword")[0]?.[0].variables).toEqual({
        entityId: "entity-1",
        password: "first-one",
      });
    });
    expect(sent("ChangeProfilePassword")).toHaveLength(0);
  });
});

describe("ProfileForm email", () => {
  afterEach(cleanup);

  it("asks for another address, and says why it was refused", async () => {
    mocks.graphqlClient.mockImplementation(async ({ query }) =>
      query.includes("ProfileEntity") ? profileResponse : tokensResponse,
    );
    mocks.askEmailChange
      .mockRejectedValueOnce(new Error("this session is too old"))
      .mockResolvedValueOnce(undefined);
    const user = userEvent.setup();
    renderProfileForm();

    await user.type(await screen.findByLabelText("New email"), "new@mail.test");
    const send = screen.getByRole("button", { name: "Send me a link" });
    await user.click(send);
    expect(await screen.findByText("this session is too old")).toBeVisible();
    expect(screen.queryByText("Check your email")).toBeNull();

    await user.click(send);
    expect(await screen.findByText("Check your email")).toBeVisible();
    expect(mocks.askEmailChange).toHaveBeenLastCalledWith("new@mail.test");
    expect(screen.queryByText("this session is too old")).toBeNull();
  });
});
